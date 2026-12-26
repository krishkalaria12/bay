//! What a new space starts with, and what the row and list of spaces say about each one.

use std::collections::{HashMap, HashSet};

use super::handle::BrowserStore;
use super::types::{BrowserSpace, SPACE_COLORS, SpaceColor};
use crate::i18n::{format_message, message};

/// The first of `choices` nothing in `used` has, else the one the fewest have, so repeats go around in turn.
pub(super) fn least_used<T: PartialEq + Copy>(choices: &[T], used: &[T]) -> T {
    *choices
        .iter()
        .min_by_key(|choice| used.iter().filter(|other| other == choice).count())
        .expect("there is always something to choose from")
}

fn free_color(spaces: &[BrowserSpace]) -> SpaceColor {
    let used: Vec<_> = spaces.iter().map(|space| space.color).collect();
    least_used(&SPACE_COLORS, &used)
}

/// What a space shows on its color when it has no emoji: its name's first letter or digit.
#[uniffi::export]
pub fn space_letter(name: String) -> String {
    name.chars()
        .find(|letter| letter.is_alphanumeric())
        .map(|letter| letter.to_uppercase().collect())
        .unwrap_or_default()
}

/// A space in the All spaces list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpaceSummary {
    pub space: BrowserSpace,
    /// The pages open in it, as the tab view shows them: no start tab, and none opened from a pin.
    pub tabs: u32,
}

#[uniffi::export]
impl BrowserStore {
    /// A new space to add after the others (`Action::CreateSpace`): `name`, with a color and an emoji no other space
    /// has while any are left.
    pub fn new_space(&self, id: String, name: String) -> BrowserSpace {
        self.read(|data| BrowserSpace {
            id,
            name,
            color: free_color(&data.spaces),
            icon: Some(super::model::unused_space_icon(&data.spaces)),
        })
    }

    /// What the New space sheet starts with, ready to create as it is: as `new_space`, named "Space 3" in the reader's
    /// language with a number no space has.
    pub fn suggest_space(&self, id: String, locale: String) -> BrowserSpace {
        let name = self.read(|data| {
            let taken: HashSet<String> = data
                .spaces
                .iter()
                .map(|space| space.name.trim().to_lowercase())
                .collect();
            let template = message(&locale, "space.default");
            (data.spaces.len() + 1..)
                .map(|index| {
                    format_message(
                        template.to_owned(),
                        HashMap::from([("index".into(), index.to_string())]),
                    )
                })
                .find(|name| !taken.contains(&name.to_lowercase()))
                .unwrap_or_default()
        });
        self.new_space(id, name)
    }

    /// Every space in order, each with how many pages it has open. Private isn't one.
    pub fn space_summaries(&self) -> Vec<SpaceSummary> {
        self.read(|data| {
            let bound: HashSet<&String> = data.pin_tabs.values().collect();
            let pages = data
                .tabs
                .iter()
                .filter(|tab| !tab.url.is_empty() && !bound.contains(&tab.id));
            let mut summaries: Vec<_> = data
                .spaces
                .iter()
                .cloned()
                .map(|space| SpaceSummary { space, tabs: 0 })
                .collect();
            // For a handful of spaces, direct comparisons are cheaper than hashing each tab's space ID.
            if summaries.len() <= 8 {
                for tab in pages {
                    for summary in &mut summaries {
                        summary.tabs += u32::from(summary.space.id == tab.space_id);
                    }
                }
            } else {
                let mut counts = HashMap::with_capacity(summaries.len());
                for tab in pages {
                    *counts.entry(tab.space_id.as_str()).or_default() += 1;
                }
                for summary in &mut summaries {
                    summary.tabs = counts
                        .get(summary.space.id.as_str())
                        .copied()
                        .unwrap_or_default();
                }
            }
            summaries
        })
    }

    /// The space after the current one, or before it: where a swipe along the row of spaces goes. `None` past either
    /// end and in Private, so no swipe wraps around or leaves Private.
    pub fn adjacent_space(&self, forward: bool) -> Option<BrowserSpace> {
        self.read(|data| {
            if data.private.showing {
                return None;
            }
            let at = data
                .spaces
                .iter()
                .position(|space| space.id == data.active_space_id)?;
            let to = if forward { at + 1 } else { at.checked_sub(1)? };
            data.spaces.get(to).cloned()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Action;
    use crate::store::PinKind;
    use crate::store::model::{PERSONAL_SPACE_ID as HOME, create_tab, space_emoji};
    use std::sync::Arc;

    fn open() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 0);
        (dir, store)
    }

    fn create(store: &BrowserStore, id: &str) -> bool {
        store.dispatch(Action::CreateSpace {
            space: store.suggest_space(id.into(), "en".into()),
            blank_tab: create_tab(&format!("{id}-tab"), 1, "", false, id),
        })
    }

    #[test]
    fn a_suggested_space_uses_what_no_other_space_has_while_any_is_left() {
        let (_dir, store) = open();
        for n in 1..space_emoji().len() {
            let space = store.suggest_space(format!("s{n}"), "en".into());
            let spaces = store.spaces();
            assert!(spaces.iter().all(|other| other.icon != space.icon));
            assert!(spaces.iter().all(|other| other.name != space.name));
            assert!(
                n >= SPACE_COLORS.len() || spaces.iter().all(|other| other.color != space.color)
            );
            assert!(create(&store, &format!("s{n}")));
        }
        // Everything is taken: the least used come around again.
        let next = store.suggest_space("more".into(), "en".into());
        assert_eq!(next.icon.as_deref(), Some(space_emoji()[1].as_str()));
    }

    #[test]
    fn a_suggested_name_skips_taken_numbers_in_the_readers_language() {
        let (_dir, store) = open();
        let name = |locale: &str| store.suggest_space("x".into(), locale.into()).name;
        assert_eq!(name("en"), "Space 2");
        assert_eq!(
            name("fr"),
            message("fr", "space.default").replace("{index}", "2")
        );
        create(&store, "a");
        store.dispatch(Action::RenameSpace {
            id: "a".into(),
            name: " space 3 ".into(),
        });
        assert_eq!(name("en"), "Space 4");
    }

    #[test]
    fn a_space_without_an_emoji_shows_its_first_letter() {
        for (name, letter) in [
            ("work", "W"),
            (" (été)", "É"),
            ("3 things", "3"),
            ("仕事", "仕"),
            ("…", ""),
        ] {
            assert_eq!(space_letter(name.into()), letter);
        }
    }

    #[test]
    fn a_created_space_needs_an_id_and_a_name_of_its_own() {
        let (_dir, store) = open();
        assert!(create(&store, "a"));
        let revision = store.revision();
        assert!(!create(&store, "a"));
        let with = |name: &str, icon: Option<&str>| Action::CreateSpace {
            space: BrowserSpace {
                icon: icon.map(str::to_owned),
                ..store.new_space("b".into(), name.into())
            },
            blank_tab: create_tab("b-tab", 2, "", false, HOME),
        };
        assert!(!store.dispatch(with("  ", None)));
        assert_eq!(store.revision(), revision);
        assert!(store.dispatch(with(&format!("  {}", "n".repeat(60)), None)));
        let made = store.spaces().pop().unwrap();
        assert_eq!(made.name, "n".repeat(40));
        assert!(made.icon.is_some());
        // Its start tab is in it, whichever space the app named.
        assert_eq!(store.active_tab_id(), "b-tab");
        assert_eq!(store.space_tabs("b".into()).len(), 1);
    }

    #[test]
    fn summaries_count_only_open_pages_in_space_order() {
        let (_dir, store) = open();
        assert_eq!(store.space_summaries()[0].tabs, 0);
        for (id, url, private) in [
            ("one", "https://one.example/", false),
            ("two", "https://two.example/", false),
            ("secret", "https://secret.example/", true),
        ] {
            assert!(store.dispatch(Action::NewTab {
                tab: create_tab(id, 2, url, private, HOME),
                background: true,
            }));
        }
        assert!(store.dispatch(Action::PinSite {
            tab_id: "two".into(),
            pin_id: "pin".into(),
            kind: PinKind::Row,
            folder_id: None,
        }));
        assert_eq!(store.space_summaries()[0].tabs, 1);

        assert!(create(&store, "a"));
        assert!(create(&store, "b"));
        for id in ["three", "four"] {
            assert!(store.dispatch(Action::NewTab {
                tab: create_tab(id, 3, "https://two.example/", false, "b"),
                background: true,
            }));
        }
        assert!(store.dispatch(Action::ReorderSpace {
            id: "b".into(),
            to: 0,
        }));
        // Exercise both sides of the direct-count cutoff with the same open pages.
        for size in [8, 9] {
            for n in store.spaces().len()..size {
                assert!(create(&store, &format!("empty-{n}")));
            }
            store.show_private();
            let summaries = store.space_summaries();
            assert_eq!(summaries.len(), size);
            let counts: Vec<_> = summaries[..3]
                .iter()
                .map(|summary| (summary.space.id.as_str(), summary.tabs))
                .collect();
            assert_eq!(counts, [("b", 2), (HOME, 1), ("a", 0)]);
            assert!(summaries[3..].iter().all(|summary| summary.tabs == 0));
        }
    }

    #[test]
    fn a_swipe_stops_at_the_ends_and_in_private() {
        let (_dir, store) = open();
        create(&store, "a");
        create(&store, "b");
        let beside = |forward| store.adjacent_space(forward).map(|space| space.id);
        assert_eq!((beside(false), beside(true)), (Some("a".into()), None));
        store.show_private();
        assert_eq!((beside(false), beside(true)), (None, None));
        store.dispatch(Action::SelectSpace {
            id: HOME.into(),
            blank_tab: None,
        });
        assert_eq!((beside(false), beside(true)), (None, Some("a".into())));
    }
}
