//! Desktop display values. Text runs are always ranges in the original UTF-8 string.
use bay_core::input::suggest::{completion_suffix, fold_for_match};
use chrono::{Datelike, Local, TimeZone};
use std::ops::Range;

pub fn age(at: f64, now: f64, archived: bool) -> String {
    let minutes = ((now - at).max(0.) / 60_000.) as u64;
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        _ if archived => format!("{}d", minutes / 1440),
        _ => {
            let (Some(then), Some(today)) = (
                Local.timestamp_millis_opt(at as i64).single(),
                Local.timestamp_millis_opt(now as i64).single(),
            ) else {
                return String::new();
            };
            let format = if minutes < 7 * 1440 {
                "%a"
            } else if then.year() == today.year() {
                "%b %-d"
            } else {
                "%Y"
            };
            then.format(format).to_string()
        }
    }
}

pub fn highlights(text: &str, typed: &str, search: bool) -> Vec<Range<usize>> {
    if typed.is_empty() || text.is_empty() {
        return vec![];
    }
    if search {
        let prefix = typed
            .trim_start()
            .strip_prefix('?')
            .unwrap_or(typed)
            .trim_start();
        return completion_suffix(prefix, text)
            .map(|suffix| text.len() - suffix.len()..text.len())
            .into_iter()
            .collect();
    }
    // NFKD and case folding can expand one character or remove a combining mark.
    let mut folded = String::new();
    let mut offsets = Vec::new();
    for (at, ch) in text.char_indices() {
        if ch.is_ascii() {
            folded.push(ch.to_ascii_lowercase());
        } else {
            folded.push_str(&fold_for_match(ch.encode_utf8(&mut [0; 4])));
        }
        offsets.resize(folded.len(), at);
    }
    offsets.push(text.len());
    let mut ranges = Vec::new();
    for word in typed.split_whitespace() {
        let needle = fold_for_match(word);
        if needle.is_empty() {
            continue;
        }
        for (i, _) in folded.match_indices(&needle) {
            let end = i + needle.len();
            let last = offsets[end - 1];
            let until = offsets[end..]
                .iter()
                .find(|&&p| p != last)
                .copied()
                .unwrap_or(text.len());
            ranges.push(offsets[i]..until);
        }
    }
    ranges.sort_unstable_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        if let Some(prev) = merged.last_mut().filter(|p| p.end >= r.start) {
            prev.end = prev.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    merged
}

/// How far down the bar reaches. Only its lower edge moves, turning back from where it stands. The rows' last change is
/// remembered so that a string of fast edits doesn't make the edge bounce.
#[derive(Default)]
pub struct BarHeight {
    from: f32,
    to: f32,
    start: f64,
    pub changed: f64,
}

impl BarHeight {
    fn value(&self, seconds: f64, now: f64) -> f32 {
        let t = ((now - self.start) / seconds).clamp(0., 1.) as f32;
        self.to + (self.from - self.to) * (1. - t).powi(3)
    }

    /// The height to draw on the way to `height`, and whether another frame is needed. The edge takes `seconds` to get
    /// there, and while more rows may come (`pending`) it waits as long after the last change before going up.
    pub fn frame(
        &mut self,
        height: f32,
        pending: bool,
        seconds: f64,
        now: f64,
        reduced: bool,
    ) -> (f32, bool) {
        if reduced || self.to == 0. {
            self.from = height;
            self.to = height;
            return (height, false);
        }
        let wait = pending && height < self.to && now - self.changed < seconds;
        if !wait && height != self.to {
            self.from = self.value(seconds, now);
            self.start = now;
            self.to = height;
        }
        (
            self.value(seconds, now),
            wait || (self.from != self.to && now - self.start < seconds),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_matches_preserve_graphemes_and_suffixes() {
        let text = "☕ Café on GitHub";
        let ranges = highlights(text, "cafe git", false);
        assert_eq!(
            ranges.into_iter().map(|r| &text[r]).collect::<Vec<_>>(),
            ["Café", "Git"]
        );
        assert_eq!(
            highlights("walking dead", "walking dea", true).as_slice(),
            std::slice::from_ref(&(11..12))
        );
        assert!(highlights("Café", "cafe", true).is_empty());
        assert_eq!(age(0., 300000., false), "5m");
        assert_eq!(age(0., 259200000., true), "3d");
    }

    /// How long the edge takes in these tests, in seconds.
    const TIME: f64 = 0.150;

    #[test]
    fn only_pending_shrinks_wait_and_reduced_motion_snaps() {
        let mut height = BarHeight::default();
        assert_eq!(height.frame(300., false, TIME, 0., false), (300., false));
        assert_eq!(height.frame(100., true, TIME, 0.1, false), (300., true));
        assert_eq!(height.frame(100., true, TIME, 0.151, false), (300., true));
        assert_eq!(height.frame(100., true, TIME, 0.31, false), (100., false));
        assert_eq!(height.frame(400., true, TIME, 0.32, false), (100., true));
        assert_eq!(height.frame(200., true, TIME, 0.33, true), (200., false));
    }

    #[test]
    fn the_lower_edge_follows_the_rows_and_fast_typing_doesnt_bounce_it() {
        let mut height = BarHeight::default();
        height.frame(300., false, TIME, 0., false);
        // Each letter leaves fewer rows until its predictions come: the edge stays.
        for letter in 1..=5 {
            let at = f64::from(letter) * 0.1;
            height.changed = at;
            assert_eq!(height.frame(140., true, TIME, at, false), (300., true));
            assert_eq!(
                height.frame(140., true, TIME, at + 0.05, false),
                (300., true)
            );
            assert_eq!(
                height.frame(300., false, TIME, at + 0.06, false),
                (300., false)
            );
        }
        // Fewer rows for good: it goes up at once, and turns back from where it is.
        assert_eq!(height.frame(140., false, TIME, 1., false), (300., true));
        let (up, moving) = height.frame(140., false, TIME, 1.05, false);
        assert!(moving && up > 140. && up < 300.);
        let (turned, _) = height.frame(260., false, TIME, 1.05, false);
        assert!((turned - up).abs() < 0.01);
        let (back, _) = height.frame(260., false, TIME, 1.1, false);
        assert!(back > up && back < 260.);
        assert_eq!(height.frame(260., false, TIME, 1.3, false), (260., false));
    }
}
