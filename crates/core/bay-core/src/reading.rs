//! Local, bounded reading positions. Tabs keep their own trail even for repeated visits to the same URL.
//! Keys contain a digest of the tab and address. We never save page text, HTML, titles or raw addresses.
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const CAPACITY: usize = 256;
/// Chromium evaluates in the main world. Never look up a page-defined reporting callback.
pub const ACTIVITY_OBSERVER: &str =
    concat!(include_str!("activity.js"), "\nwatchPageActivity(null);");
pub const PAGE_OUTLINE: &str = include_str!("outline.js");
/// Shared with both phone page-script bundles. Reads only the already loaded text document.
pub const MARKDOWN_DOCUMENT: &str = include_str!("markdown.js");
const OBSERVER: &str = include_str!("reading.js");

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
struct Position {
    entry: String,
    slot: u32,
    // Navigation API keys can change when an engine reconstructs its native back/forward list.
    #[serde(skip_deserializing)]
    restored: bool,
    fraction: f64,
    paragraph: Option<u32>,
    // List rows are independent of paragraph ordinals, including for pre-existing marks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    row: Option<u32>,
    offset: f64,
    article: bool,
}

impl Position {
    fn percent(&self, unfinished_only: bool) -> i32 {
        if self.fraction == 0.0 || (unfinished_only && (!self.article || self.fraction >= 0.98)) {
            return 0;
        }
        (self.fraction * 100.0).round().clamp(1.0, 100.0) as i32
    }
}

/// Only the fields needed to match a tab to its current reading position.
#[derive(uniffi::Record)]
pub struct ReadingPage {
    pub tab_id: String,
    pub url: String,
    pub private_tab: bool,
}

#[derive(Deserialize)]
struct Report {
    #[serde(rename = "type")]
    kind: String,
    url: String,
    #[serde(default, rename = "sessionOnly")]
    session_only: bool,
    #[serde(flatten)]
    position: Position,
}

#[derive(Clone, Deserialize, Serialize)]
struct Mark {
    space: String,
    page: String,
    position: Position,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct State {
    disabled: bool,
    // Oldest first, so the current entry also supplies a card's marker while the renderer is asleep.
    marks: Vec<Mark>,
    // Back still works when Remember Reading Progress is off. These positions are never
    // serialized, exposed to Continue Reading or included in sync.
    #[serde(skip)]
    session: Vec<Mark>,
    /// Counts the changes to `disabled` and `marks`.
    #[serde(skip)]
    revision: u64,
}

#[derive(uniffi::Object)]
pub struct ReadingProgress {
    state: Mutex<State>,
    writer: Option<(mpsc::Sender<State>, std::thread::JoinHandle<()>)>,
}

impl Drop for ReadingProgress {
    fn drop(&mut self) {
        // Finish the final write before another profile instance can reopen this directory.
        if let Some((sender, writer)) = self.writer.take() {
            drop(sender);
            let _ = writer.join();
        }
    }
}

fn page_key(tab_id: &str, url: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(tab_id);
    digest.update([0]);
    digest.update(url);
    hex::encode(digest.finalize())
}

impl ReadingProgress {
    pub fn desktop_script(&self, tab_id: &str, url: &str, private_tab: bool) -> Option<String> {
        let options = self.options(tab_id, url, private_tab)?;
        Some(format!(
            "const readingOptions = {{...{options}, desktop: true, nativeIndex: typeof bayHistoryIndex === 'number' ? bayHistoryIndex : undefined}};\n{OBSERVER}"
        ))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Counts a change to what is kept, and writes it.
    fn save(&self, state: &mut State) {
        state.revision += 1;
        if let Some((writer, _)) = &self.writer {
            let _ = writer.send(state.clone());
        }
    }
}

#[uniffi::export]
impl ReadingProgress {
    /// An empty directory keeps the feature in memory, e.g. in a desktop window without a profile.
    #[uniffi::constructor]
    pub fn new(documents_dir: String) -> Arc<Self> {
        let mut state = State::default();
        let writer = if documents_dir.is_empty() {
            None
        } else {
            let file = PathBuf::from(documents_dir).join("reading.json");
            if let Some(saved) = fs::read(&file)
                .ok()
                .and_then(|data| serde_json::from_slice(&data).ok())
            {
                state = saved;
                for mark in &mut state.marks {
                    mark.position.restored = true;
                }
            }
            let (tx, rx) = mpsc::channel::<State>();
            std::thread::Builder::new()
                .name("bay-reading-save".into())
                .spawn(move || {
                    let draft = file.with_extension("json.tmp");
                    while let Ok(mut next) = rx.recv() {
                        // Coalesce bursts from tabs going into the background. Keep IO off the UI thread.
                        for newer in rx.try_iter() {
                            next = newer;
                        }
                        if let Ok(bytes) = serde_json::to_vec(&next)
                            && fs::write(&draft, bytes).is_ok()
                        {
                            let _ = fs::rename(&draft, &file);
                        }
                    }
                })
                .ok()
                .map(|thread| (tx, thread))
        };
        Arc::new(Self {
            state: Mutex::new(state),
            writer,
        })
    }

    pub fn enabled(&self) -> bool {
        !self.state().disabled
    }

    /// Moves on with every change `percent` and `percents` can answer differently for.
    pub fn revision(&self) -> u64 {
        self.state().revision
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut state = self.state();
        state.disabled = !enabled;
        state.session.clear();
        if !enabled {
            state.marks.clear();
        }
        self.save(&mut state);
    }

    pub fn clear_space(&self, space: Option<String>) {
        let mut state = self.state();
        let keep = |m: &Mark| space.as_ref().is_some_and(|id| m.space != *id);
        state.marks.retain(keep);
        state.session.retain(keep);
        self.save(&mut state);
    }

    /// Serialized arguments for the phone apps’ shared page script and the desktop observer.
    pub fn options(&self, tab_id: &str, url: &str, private_tab: bool) -> Option<String> {
        if private_tab || !crate::input::address::is_web_url(url) {
            return None;
        }
        let state = self.state();
        let key = page_key(tab_id, url);
        let entries = if state.disabled {
            &state.session
        } else {
            &state.marks
        };
        let marks: Vec<_> = entries
            .iter()
            .rev()
            .filter(|m| m.page == key)
            .map(|m| &m.position)
            .collect();
        Some(
            serde_json::json!({"url": url, "saved": marks, "sessionOnly": state.disabled})
                .to_string(),
        )
    }

    /// Seed only a new tab's first entry, after the user chooses Resume. Its observer replaces the
    /// estimate with a local position once layout settles.
    pub fn resume_synced(
        &self,
        space: &str,
        tab_id: &str,
        url: &str,
        private_tab: bool,
        percent: i32,
    ) {
        if private_tab || !(1..=98).contains(&percent) || !crate::input::address::is_web_url(url) {
            return;
        }
        let mut state = self.state();
        let page = page_key(tab_id, url);
        if state.disabled || state.marks.iter().any(|mark| mark.page == page) {
            return;
        }
        if state.marks.len() >= CAPACITY {
            state.marks.remove(0);
        }
        state.marks.push(Mark {
            space: space.to_owned(),
            page,
            position: Position {
                entry: "synced".into(),
                slot: 0,
                restored: true,
                fraction: f64::from(percent) / 100.,
                paragraph: None,
                row: None,
                offset: 0.,
                article: true,
            },
        });
        self.save(&mut state);
    }

    /// The engine supplies the tab and current URL. Reject reports from a previous document.
    pub fn observe(
        &self,
        space: &str,
        tab_id: &str,
        url: &str,
        private_tab: bool,
        message: &str,
    ) -> bool {
        if private_tab || message.len() > 16384 {
            return false;
        }
        let Ok(Report {
            kind,
            url: source,
            session_only,
            position,
        }) = serde_json::from_str::<Report>(message)
        else {
            return false;
        };
        if kind != "reading"
            || source != url
            || !crate::input::address::is_web_url(url)
            || !(0.0..=1.0).contains(&position.fraction)
            || !(-1.0..=1.0).contains(&position.offset)
            || (position.paragraph.is_some() && position.row.is_some())
            || position.entry.is_empty()
            || position.entry.len() > 80
            || !position
                .entry
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        let mut state = self.state();
        // A delayed report after the preference changes must never cross the storage boundary.
        if session_only != state.disabled {
            return false;
        }
        let marks = if session_only {
            &mut state.session
        } else {
            &mut state.marks
        };
        let page = page_key(tab_id, url);
        let last = marks.iter().rev().find(|m| m.page == page);
        if last.is_none() && position.fraction == 0.0
            || last.is_some_and(|m| m.position == position)
        {
            return false;
        }
        marks.retain(|m| {
            m.page != page
                || (m.position.entry != position.entry && m.position.slot != position.slot)
        });
        // A zero stops another entry for the same URL showing through when we return to its top.
        if position.fraction > 0.0
            || marks
                .iter()
                .any(|m| m.page == page && m.position.fraction > 0.0)
        {
            if marks.len() >= CAPACITY {
                marks.remove(0);
            }
            marks.push(Mark {
                space: space.to_owned(),
                page,
                position,
            });
        } else {
            marks.retain(|m| m.page != page);
        }
        if !session_only {
            self.save(&mut state);
        }
        !session_only
    }

    /// Zero means no marker. Continue Reading only includes unfinished articles.
    pub fn percent(
        &self,
        tab_id: &str,
        url: &str,
        private_tab: bool,
        unfinished_only: bool,
    ) -> i32 {
        let state = self.state();
        if state.disabled || private_tab || state.marks.is_empty() {
            return 0;
        }
        let page = page_key(tab_id, url);
        let Some(mark) = state.marks.iter().rev().find(|m| m.page == page) else {
            return 0;
        };
        mark.position.percent(unfinished_only)
    }

    /// One percentage per page, in input order, from a single snapshot of saved progress.
    pub fn percents(&self, pages: Vec<ReadingPage>, unfinished_only: bool) -> Vec<i32> {
        let state = self.state();
        if state.disabled || state.marks.is_empty() {
            return vec![0; pages.len()];
        }
        // The newest entry wins even when its zero hides an earlier unfinished article.
        let mut latest = HashMap::with_capacity(state.marks.len());
        for mark in &state.marks {
            latest.insert(mark.page.clone(), mark.position.percent(unfinished_only));
        }
        drop(state);
        pages
            .iter()
            .map(|page| {
                if page.private_tab {
                    return 0;
                }
                latest
                    .get(&page_key(&page.tab_id, &page.url))
                    .copied()
                    .unwrap_or(0)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://example.test/chapter?private=query";

    fn report(entry: &str, fraction: f64, article: bool) -> String {
        serde_json::json!({
            "type": "reading", "url": URL, "entry": entry, "fraction": fraction,
            "paragraph": 4, "offset": -0.1, "article": article, "slot": u32::from(entry == "b"),
        })
        .to_string()
    }

    #[test]
    fn repeated_addresses_keep_separate_history_entries_without_storing_urls() {
        let progress = ReadingProgress::new(String::new());
        let record =
            |key, value| progress.observe("space", "tab", URL, false, &report(key, value, true));
        assert!(record("a", 0.34));
        assert!(record("b", 0.72));
        let seen = progress.revision();
        assert!(!record("b", 0.72));
        assert_eq!(progress.revision(), seen);
        assert_eq!(progress.percent("tab", URL, false, true), 72);
        assert_eq!(progress.percent("other", URL, false, false), 0);
        assert!(record("a", 0.0));
        assert_eq!(progress.percent("tab", URL, false, false), 0);
        let options = progress.options("tab", URL, false).unwrap();
        let args: serde_json::Value = serde_json::from_str(&options).unwrap();
        assert_eq!(args["saved"][0]["entry"], "a");
        assert_eq!(args["saved"][1]["fraction"], 0.72);
        assert_eq!(args["saved"][1]["paragraph"], 4);
        let json = serde_json::to_string(&*progress.state()).unwrap();
        assert!(!json.contains("example.test"));
        assert!(!json.contains("private=query"));
        let seen = progress.revision();
        progress.clear_space(Some("space".into()));
        assert!(progress.state().marks.is_empty());
        assert!(progress.revision() > seen);
    }

    #[test]
    fn list_anchors_round_trip_without_overwriting_paragraph_marks() {
        let progress = ReadingProgress::new(String::new());
        let mut mark: serde_json::Value = serde_json::from_str(&report("a", 0.47, false)).unwrap();
        mark["row"] = 42.into();
        assert!(!progress.observe("s", "tab", URL, false, &mark.to_string()));
        mark["paragraph"] = serde_json::Value::Null;
        assert!(progress.observe("s", "tab", URL, false, &mark.to_string()));
        assert!(progress.observe("s", "tab", URL, false, &report("b", 0.2, true)));
        let options = progress.options("tab", URL, false).unwrap();
        let args: serde_json::Value = serde_json::from_str(&options).unwrap();
        assert_eq!(args["saved"][0]["paragraph"], 4);
        assert_eq!(args["saved"][1]["row"], 42);
        assert_eq!(args["saved"][1]["offset"], -0.1);
    }

    #[test]
    fn reopening_preserves_the_current_entry_and_disabling_forgets_every_space() {
        let dir = tempfile::tempdir().unwrap();
        let open = || ReadingProgress::new(dir.path().to_string_lossy().into_owned());
        {
            let progress = open();
            assert!(progress.observe("one", "tab", URL, false, &report("a", 0.42, true)));
            assert!(progress.observe("two", "other", URL, false, &report("b", 0.82, true)));
        }
        {
            let progress = open();
            assert_eq!(progress.percent("tab", URL, false, false), 42);
            assert_eq!(progress.percent("other", URL, false, false), 82);
            assert!(
                progress
                    .state()
                    .marks
                    .iter()
                    .all(|mark| mark.position.restored)
            );
            progress.clear_space(Some("one".into()));
            assert_eq!(progress.percent("tab", URL, false, false), 0);
            assert_eq!(progress.percent("other", URL, false, false), 82);
            progress.clear_space(None);
            assert!(progress.state().marks.is_empty());
            assert!(progress.observe("two", "other", URL, false, &report("b", 0.82, true)));
            progress.set_enabled(false);
        }
        let progress = open();
        assert!(!progress.enabled());
        assert!(progress.state().marks.is_empty());
    }

    #[test]
    fn a_synced_position_seeds_only_a_new_public_tab_and_yields_to_the_local_observer() {
        let reading = ReadingProgress::new(String::new());
        reading.resume_synced("a", "tab", URL, true, 58);
        reading.resume_synced("a", "tab", URL, false, 150);
        assert_eq!(reading.percent("tab", URL, false, true), 0);
        reading.resume_synced("a", "tab", URL, false, 58);
        assert_eq!(reading.percent("tab", URL, false, true), 58);
        assert_eq!(reading.percent("another-tab", URL, false, true), 0);
        let options = reading.options("tab", URL, false).unwrap();
        let options: serde_json::Value = serde_json::from_str(&options).unwrap();
        assert_eq!(options["saved"][0]["restored"], true);
        assert!(reading.observe("a", "tab", URL, false, &report("a", 0.66, true)));
        reading.resume_synced("a", "tab", URL, false, 30);
        assert_eq!(reading.percent("tab", URL, false, true), 66);
        reading.set_enabled(false);
        reading.resume_synced("a", "tab", URL, false, 30);
        reading.set_enabled(true);
        assert_eq!(reading.percent("tab", URL, false, true), 0);
    }

    #[test]
    fn private_stale_or_invalid_reports_cannot_create_markers() {
        let progress = ReadingProgress::new(String::new());
        let message = report("a", 0.42, true);
        assert!(progress.options("tab", URL, true).is_none());
        assert!(progress.options("tab", "bay://settings", false).is_none());
        assert!(!progress.observe("space", "tab", URL, true, &message));
        assert!(!progress.observe("space", "tab", "https://other.test/", false, &message));
        for bad in [
            report("b", 2.0, true),
            report("", 0.4, true),
            report("c", 0.0, true),
        ] {
            assert!(!progress.observe("space", "tab", URL, false, &bad));
        }
        assert!(progress.state().marks.is_empty());
        assert!(progress.observe("space", "tab", URL, false, &message));
        assert_eq!(progress.percent("tab", URL, true, false), 0);
        progress.set_enabled(false);
        assert!(!progress.observe("space", "tab", URL, false, &message));
        progress.set_enabled(true);
        assert_eq!(progress.percent("tab", URL, false, false), 0);
    }

    #[test]
    fn disabled_reading_keeps_only_live_public_entries_and_drops_late_reports_on_toggle() {
        let dir = tempfile::tempdir().unwrap();
        let open = || ReadingProgress::new(dir.path().to_string_lossy().into_owned());
        let options = |reading: &ReadingProgress| -> serde_json::Value {
            serde_json::from_str(&reading.options("tab", URL, false).unwrap()).unwrap()
        };
        let mut mark: serde_json::Value = serde_json::from_str(&report("a", 0.47, false)).unwrap();
        mark["sessionOnly"] = true.into();
        let reading = open();
        reading.set_enabled(false);
        assert!(!reading.observe("space", "tab", URL, true, &mark.to_string()));
        assert_eq!(options(&reading)["saved"], serde_json::json!([]));
        // The return value is a request to refresh a reading card. There is no card in this mode.
        assert!(!reading.observe("space", "tab", URL, false, &mark.to_string()));
        assert_eq!(options(&reading)["sessionOnly"], true);
        assert_eq!(options(&reading)["saved"][0]["fraction"], 0.47);
        assert_eq!(reading.percent("tab", URL, false, false), 0);
        assert!(
            !serde_json::to_string(&*reading.state())
                .unwrap()
                .contains("0.47")
        );
        reading.clear_space(Some("space".into()));
        assert_eq!(options(&reading)["saved"], serde_json::json!([]));
        reading.observe("space", "tab", URL, false, &mark.to_string());
        drop(reading);
        let reading = open();
        assert!(!reading.enabled());
        assert_eq!(options(&reading)["saved"], serde_json::json!([]));
        reading.set_enabled(true);
        assert!(!reading.observe("space", "tab", URL, false, &mark.to_string()));
        assert_eq!(options(&reading)["saved"], serde_json::json!([]));
    }

    #[test]
    fn batch_matches_individual_pages_in_order_including_hidden_history() {
        let reading = ReadingProgress::new(String::new());
        let page = |tab: &str, url: &str, private_tab| ReadingPage {
            tab_id: tab.into(),
            url: url.into(),
            private_tab,
        };
        let pages = || {
            vec![
                page("tab", URL, false),
                page("tiny", URL, true),
                page("tiny", URL, false),
                page("tab", "https://example.test/other", false),
                page("tab", URL, false),
            ]
        };
        assert!(reading.percents(vec![], true).is_empty());
        assert_eq!(reading.percents(pages(), true), [0; 5]);
        assert!(reading.observe("s", "tiny", URL, false, &report("a", 0.001, true)));
        assert!(reading.observe("s", "tab", URL, false, &report("a", 0.34, true)));
        for (fraction, article, percent, unfinished) in [
            (0.979, true, 98, 98),
            (0.98, true, 98, 0),
            (0.42, false, 42, 0),
            (0.0, true, 0, 0),
        ] {
            assert!(reading.observe("s", "tab", URL, false, &report("b", fraction, article)));
            for (only, expected) in [(false, percent), (true, unfinished)] {
                assert_eq!(reading.percent("tab", URL, false, only), expected);
                assert_eq!(
                    reading.percents(pages(), only),
                    [expected, 0, 1, 0, expected]
                );
            }
        }
        reading.set_enabled(false);
        assert_eq!(reading.percents(pages(), false), [0; 5]);
    }

    #[test]
    fn continue_reading_excludes_finished_and_non_article_pages() {
        let progress = ReadingProgress::new(String::new());
        for (fraction, article, percent, unfinished) in [
            (0.12, false, 12, 0),
            (0.72, true, 72, 72),
            (0.99, true, 99, 0),
            (0.0, false, 0, 0),
        ] {
            progress.observe("space", "tab", URL, false, &report("a", fraction, article));
            assert_eq!(progress.percent("tab", URL, false, false), percent);
            assert_eq!(progress.percent("tab", URL, false, true), unfinished);
        }
        assert!(progress.state().marks.is_empty());
    }
}
