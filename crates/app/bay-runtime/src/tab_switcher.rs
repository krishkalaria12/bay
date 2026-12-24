//! The ⌃⇥ tab switcher's list: the recent tabs, and the one letting go of ⌃ goes to.

#[derive(Clone, Debug)]
pub struct RecentTabs {
    ids: Vec<String>,
    index: usize,
    /// Where the pointer was last seen over the list.
    pointer: Option<(f32, f32)>,
}

impl RecentTabs {
    /// Starts on the tab used before this one, or going backward on the oldest. `None` with no other tab to go to.
    pub fn new(ids: Vec<String>, backward: bool) -> Option<Self> {
        if ids.len() < 2 {
            return None;
        }
        Some(Self {
            index: if backward { ids.len() - 1 } else { 1 },
            ids,
            pointer: None,
        })
    }

    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn chosen(&self) -> &str {
        self.ids.get(self.index).map_or("", String::as_str)
    }

    /// Goes to the next tab, or the one before, round the ends.
    pub fn step(&mut self, backward: bool) {
        let count = self.ids.len().max(1);
        let by = if backward { count - 1 } else { 1 };
        self.index = (self.index + by) % count;
    }

    /// Chooses a tab, and says whether that changed the choice.
    pub fn pick(&mut self, id: &str) -> bool {
        let at = self.ids.iter().position(|other| other == id);
        let Some(at) = at.filter(|at| *at != self.index) else {
            return false;
        };
        self.index = at;
        true
    }

    /// Drops the tabs that aren't `open` any more, and says whether there were any. When the chosen one closed, the
    /// one after it is chosen, or the last.
    pub fn retain(&mut self, open: impl Fn(&str) -> bool) -> bool {
        let before = self.ids.len();
        let index = self.ids[..self.index].iter().filter(|id| open(id)).count();
        self.ids.retain(|id| open(id));
        self.index = index.min(self.ids.len().saturating_sub(1));
        self.ids.len() != before
    }

    /// Whether the pointer moved over the list. The first sight of it doesn't count: the list may have opened under it.
    pub fn pointer_moved(&mut self, at: (f32, f32)) -> bool {
        self.pointer.replace(at).is_some_and(|before| before != at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recent(ids: &[&str], backward: bool) -> Option<RecentTabs> {
        RecentTabs::new(ids.iter().map(|id| (*id).to_owned()).collect(), backward)
    }

    #[test]
    fn it_needs_another_tab_to_go_to() {
        assert!(recent(&[], false).is_none());
        assert!(recent(&["a"], true).is_none());
        assert_eq!(recent(&["a", "b", "c"], false).unwrap().chosen(), "b");
        assert_eq!(recent(&["a", "b", "c"], true).unwrap().chosen(), "c");
    }

    #[test]
    fn steps_go_round_the_ends() {
        let mut tabs = recent(&["a", "b", "c"], false).unwrap();
        tabs.step(false);
        tabs.step(false);
        assert_eq!(tabs.chosen(), "a");
        tabs.step(true);
        assert_eq!(tabs.chosen(), "c");
    }

    #[test]
    fn a_closed_tab_leaves_the_choice_where_it_was() {
        let mut tabs = recent(&["a", "b", "c", "d"], true).unwrap();
        assert!(!tabs.retain(|_| true));
        assert!(tabs.retain(|id| id != "a"));
        assert_eq!(tabs.chosen(), "d");
        assert!(tabs.retain(|id| id != "d"));
        assert_eq!(tabs.chosen(), "c");
        assert!(tabs.pick("b"));
        assert!(tabs.retain(|id| id != "b"));
        assert_eq!((tabs.chosen(), tabs.index()), ("c", 0));
        assert!(tabs.retain(|_| false));
        tabs.step(true);
        assert_eq!(tabs.chosen(), "");
    }

    #[test]
    fn only_a_moved_pointer_counts() {
        let mut tabs = recent(&["a", "b"], false).unwrap();
        assert!(!tabs.pointer_moved((10., 10.)));
        assert!(!tabs.pointer_moved((10., 10.)));
        assert!(tabs.pointer_moved((10., 11.)));
        assert!(!tabs.pick("b"));
        assert!(!tabs.pick("gone"));
        assert!(tabs.pick("a"));
    }
}
