//! Only the current foreground destination can complete a switch. This state is
//! local to the consent period and is never included in a payload.
use super::{Journey, Performance};

#[derive(Default)]
pub struct Activation {
    window: String,
    tab: String,
    panel: String,
    sequence: u64,
    pending: Option<Journey>,
    feedback: bool,
    probing: Option<(u64, u64)>,
}

impl Activation {
    /// A private window or loss of focus invalidates outstanding replies.
    pub fn clear(&mut self) {
        self.window.clear();
        self.tab.clear();
        self.panel.clear();
        self.pending = None;
    }

    pub fn select(
        &mut self,
        window: &str,
        tab: &str,
        panel: &str,
        at: u64,
        perf: &mut Performance,
    ) {
        if self.window == window && self.tab == tab && self.panel == panel {
            return;
        }
        // A search result can activate a tab in another regular window.
        // The first selection after launch or Private establishes a baseline.
        let changed = !self.window.is_empty() && self.tab != tab && !tab.is_empty();
        let opened = !panel.is_empty() && (self.panel != panel || self.window != window);
        window.clone_into(&mut self.window);
        tab.clone_into(&mut self.tab);
        panel.clone_into(&mut self.panel);
        if self.pending == Some(Journey::Switch)
            && perf
                .pending
                .get(&Journey::Switch)
                .is_some_and(|start| at.saturating_sub(*start) <= Journey::Switch.timeout())
        {
            perf.superseded += 1;
        }
        self.sequence += 1;
        self.feedback = false;
        self.probing = None;
        self.pending = if opened {
            Some(Journey::NewTab)
        } else if changed {
            perf.begin(Journey::Selection, at);
            Some(Journey::Switch)
        } else {
            None
        };
        if let Some(kind) = self.pending {
            perf.begin(kind, at);
        }
    }

    pub fn rendering(&self, window: &str) -> Option<u64> {
        self.pending
            .filter(|_| self.window == window)
            .map(|_| self.sequence)
    }

    /// Return a single probe request per live document. Cold pages can acquire
    /// their first document after selection feedback has already been drawn.
    pub fn submitted(
        &mut self,
        seq: u64,
        input_ready: bool,
        document: Option<(u64, u64)>,
        at: u64,
        perf: &mut Performance,
    ) -> bool {
        if seq != self.sequence {
            return false;
        }
        let Some(kind) = self.pending else {
            return false;
        };
        if perf
            .pending
            .get(&kind)
            .is_none_or(|start| at.saturating_sub(*start) > kind.timeout())
        {
            self.pending = None;
            return false;
        }
        if kind == Journey::NewTab {
            if input_ready {
                perf.finish(kind, at);
                self.pending = None;
            }
            return false;
        }
        if !self.feedback {
            perf.finish(Journey::Selection, at);
            self.feedback = true;
        }
        if document.is_some() && document != self.probing {
            self.probing = document;
            return true;
        }
        false
    }

    pub fn drawn(&mut self, seq: u64, document: (u64, u64), at: u64, perf: &mut Performance) {
        if self.sequence == seq
            && self.pending == Some(Journey::Switch)
            && self.probing == Some(document)
        {
            self.pending = None;
            perf.finish(Journey::Switch, at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_destination_can_finish_once() {
        let mut p = Performance::default();
        let mut a = Activation::default();
        a.select("w", "a", "", 0, &mut p);
        a.select("w", "b", "", 1, &mut p);
        let old = a.rendering("w").unwrap();
        assert!(a.rendering("other").is_none());
        assert!(a.submitted(old, false, Some((1, 2)), 5, &mut p));
        a.select("w", "c", "", 10, &mut p);
        a.select("w", "c", "", 14, &mut p);
        let new = a.rendering("w").unwrap();
        assert!(!a.submitted(old, false, Some((1, 2)), 15, &mut p));
        assert!(!a.submitted(new, false, None, 16, &mut p));
        assert!(a.submitted(new, false, Some((2, 1)), 17, &mut p));
        assert!(a.submitted(new, false, Some((2, 2)), 19, &mut p));
        a.drawn(old, (1, 2), 20, &mut p);
        a.drawn(new, (2, 1), 21, &mut p);
        a.drawn(new, (2, 2), 30, &mut p);
        a.drawn(new, (2, 2), 40, &mut p);
        let out = p.take();
        assert_eq!(out["switch_superseded"], 1);
        assert_eq!(out["journey_selection_n"], 2);
        assert_eq!(out["journey_selection_max_ms"], 6);
        assert_eq!(out["journey_switch_n"], 1);
        assert_eq!(out["journey_switch_max_ms"], 20);
        assert_eq!(p.take(), serde_json::json!({}));
    }

    #[test]
    fn a_cross_window_switch_rejects_the_old_frame_and_expires() {
        let mut a = Activation::default();
        let mut p = Performance::default();
        a.select("work", "a", "", 0, &mut p);
        a.select("work", "b", "", 1, &mut p);
        let old = a.rendering("work").unwrap();
        a.select("home", "c", "", 7, &mut p);
        assert!(a.rendering("work").is_none());
        let new = a.rendering("home").unwrap();
        assert!(!a.submitted(old, false, Some((42, 3)), 9, &mut p));
        assert!(a.submitted(new, false, Some((45, 1)), 12, &mut p));
        a.drawn(new, (45, 1), 14, &mut p);
        a.select("work", "d", "", 15, &mut p);
        a.select("work", "e", "", 25_000, &mut p);
        let out = p.take();
        assert_eq!(out["switch_superseded"], 1);
        assert_eq!(out["journey_selection_max_ms"], 5);
        assert_eq!(out["journey_switch_max_ms"], 7);
    }

    #[test]
    fn diagnostics_contain_only_registered_aggregates() {
        let mut a = Activation::default();
        let mut p = Performance::default();
        a.select("private-label", "old-tab", "", 0, &mut p);
        a.select("private-label", "intermediate-tab", "", 1, &mut p);
        a.select("private-label", "secret-tab", "", 2, &mut p);
        let ticket = a.rendering("private-label").unwrap();
        assert!(a.submitted(ticket, false, Some((500, 100)), 3, &mut p));
        a.drawn(ticket, (500, 100), 6, &mut p);
        let payload = p.take();
        assert_eq!(
            crate::sanitize::clean_properties("perf_summary", &payload),
            Some(payload.clone())
        );
        assert!(!payload.to_string().contains("secret-tab"));
        assert!(!payload.to_string().contains("private-label"));

        // On consent reset the receiver is replaced. A late draw without
        // an active destination cannot revive a measurement.
        let mut next = Activation::default();
        let mut perf = Performance::default();
        next.drawn(ticket, (500, 100), 12, &mut perf);
        assert_eq!(perf.take(), serde_json::json!({}));
    }

    #[test]
    fn new_tab_waits_for_focus_and_private_transitions_cancel() {
        let mut a = Activation::default();
        let mut p = Performance::default();
        a.select("w", "a", "new", 1, &mut p);
        let seq = a.rendering("w").unwrap();
        a.submitted(seq, false, None, 2, &mut p);
        assert_eq!(p.take(), serde_json::json!({}));
        a.submitted(seq, true, None, 10, &mut p);
        assert_eq!(p.take()["journey_new_tab_max_ms"], 9);
        a.select("w", "b", "", 11, &mut p);
        let old = a.rendering("w").unwrap();
        a.clear();
        a.submitted(old, true, Some((42, 7)), 12, &mut p);
        a.drawn(old, (42, 7), 13, &mut p);
        assert_eq!(p.take(), serde_json::json!({}));
    }
}
