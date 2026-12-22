//! A session-only visit trail. Each window and Space owns its own cursor.
//! Keep IDs only: looking for a destination never wakes a page or changes its recency.

const LIMIT: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabTrail {
    visits: Vec<String>,
    cursor: usize,
}

impl TabTrail {
    pub fn record(&mut self, id: &str) {
        if self
            .visits
            .get(self.cursor)
            .is_some_and(|current| current == id)
        {
            return;
        }
        self.visits.truncate(self.cursor + 1);
        if self.visits.len() == LIMIT {
            self.visits.remove(0);
        }
        self.cursor = self.visits.len();
        self.visits.push(id.to_owned());
    }

    /// Skip closed or moved tabs, including repeats of the current tab exposed by a close.
    pub fn destination(&self, forward: bool, live: impl Fn(&str) -> bool) -> Option<usize> {
        let current = self.visits.get(self.cursor)?;
        let mut index = self.cursor;
        loop {
            index = if forward {
                index.checked_add(1)?
            } else {
                index.checked_sub(1)?
            };
            let id = self.visits.get(index)?;
            if id != current && live(id) {
                return Some(index);
            }
        }
    }

    pub fn jump(&mut self, index: usize) -> Option<String> {
        let id = self.visits.get(index)?.clone();
        self.cursor = index;
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisits_and_forward_branch() {
        let mut trail = TabTrail::default();
        for id in ["A", "B", "C"] {
            trail.record(id);
        }
        for id in ["B", "A"] {
            let index = trail.destination(false, |_| true).unwrap();
            assert_eq!(trail.jump(index).as_deref(), Some(id));
            trail.record(id);
        }
        assert!(trail.destination(false, |_| true).is_none());
        assert!(trail.destination(true, |_| true).is_some());
        trail.record("D");
        assert!(trail.destination(true, |_| true).is_none());
        assert_eq!(trail.visits, ["A", "D"]);
    }

    #[test]
    fn bounded_and_skips_closed_and_repeated_tabs() {
        let mut trail = TabTrail::default();
        for i in 0..100 {
            trail.record(&i.to_string());
        }
        for id in ["A", "B", "A"] {
            trail.record(id);
        }
        assert_eq!(trail.visits.len(), LIMIT);
        let index = trail.destination(false, |id| id != "B").unwrap();
        assert_eq!(trail.jump(index).as_deref(), Some("99"));
        let index = trail.destination(true, |_| true).unwrap();
        assert_eq!(trail.jump(index).as_deref(), Some("A"));
    }
}
