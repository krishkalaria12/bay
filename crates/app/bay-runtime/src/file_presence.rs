//! What the disk last said about each file, and which files are due to be asked about.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How long an answer holds before the next draw has it checked again.
pub const FRESH: Duration = Duration::from_secs(2);
/// Far more files than the lists show at once.
pub const KEPT: usize = 2048;

struct Answer {
    there: bool,
    asked: Instant,
    checked: Option<Instant>,
    checking: bool,
    /// The file changed during its check, whose answer no longer counts.
    outdated: bool,
}

#[derive(Default)]
pub struct Answers {
    files: HashMap<String, Answer>,
    due: Vec<String>,
    /// Downloads last drawn before they finished, by id.
    arriving: HashSet<String>,
    swept: Option<Instant>,
}

impl Answers {
    /// Whether the file is there, as last heard; an unknown or old answer makes it due for a check.
    pub fn ask(&mut self, path: &str, now: Instant) -> bool {
        if path.is_empty() {
            return false;
        }
        if !self.files.contains_key(path) {
            if !self.has_room(now) {
                return true;
            }
            self.files.insert(
                path.to_owned(),
                Answer {
                    there: true,
                    asked: now,
                    checked: None,
                    checking: false,
                    outdated: false,
                },
            );
        }
        let Some(file) = self.files.get_mut(path) else {
            return true;
        };
        file.asked = now;
        let fresh = file
            .checked
            .is_some_and(|at| now.duration_since(at) < FRESH);
        if !fresh && !file.checking {
            file.checking = true;
            self.due.push(path.to_owned());
        }
        file.there
    }

    pub fn any_due(&self) -> bool {
        !self.due.is_empty()
    }

    /// The files to check now. None is due again before its answer is in.
    pub fn take_due(&mut self) -> Vec<String> {
        std::mem::take(&mut self.due)
    }

    /// Takes in a batch of checks; whether any changed what was drawn.
    pub fn answer(&mut self, found: &[(String, bool)], now: Instant) -> bool {
        let mut changed = false;
        for (path, there) in found {
            let Some(file) = self.files.get_mut(path) else {
                continue;
            };
            if std::mem::take(&mut file.outdated) {
                self.due.push(path.clone());
                continue;
            }
            file.checking = false;
            file.checked = Some(now);
            changed |= std::mem::replace(&mut file.there, *there) != *there;
        }
        changed
    }

    /// Takes the file to be there until it is checked anew.
    pub fn forget(&mut self, path: &str) {
        if let Some(file) = self.files.get_mut(path) {
            file.there = true;
            file.checked = None;
            file.outdated = file.checking;
        }
    }

    /// A download was drawn before it finished.
    pub fn arriving(&mut self, id: &str) {
        if !self.arriving.contains(id) {
            self.arriving.insert(id.to_owned());
        }
    }

    /// A download was drawn finished. The first time, what was known of its path was about an earlier file.
    pub fn arrived(&mut self, id: &str, path: &str) {
        if self.arriving.remove(id) {
            self.forget(path);
        }
    }

    /// Makes room by dropping files no longer drawn. With none to drop a new file goes unremembered and unchecked:
    /// dropping a drawn one would have the two push each other out at every draw.
    fn has_room(&mut self, now: Instant) -> bool {
        if self.files.len() < KEPT {
            return true;
        }
        if self.swept.is_some_and(|at| now.duration_since(at) < FRESH) {
            return false;
        }
        self.swept = Some(now);
        self.files
            .retain(|_, file| file.checking || now.duration_since(file.asked) < FRESH);
        self.files.len() < KEPT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    fn paths(count: usize) -> Vec<String> {
        (0..count).map(|i| format!("/downloads/{i}.pdf")).collect()
    }

    fn draw(answers: &mut Answers, paths: &[String], now: Instant) -> Vec<bool> {
        paths.iter().map(|path| answers.ask(path, now)).collect()
    }

    fn check(answers: &mut Answers, missing: &[&str], now: Instant) -> (usize, bool) {
        let due = answers.take_due();
        let found: Vec<_> = due
            .into_iter()
            .map(|path| {
                let there = !missing.contains(&path.as_str());
                (path, there)
            })
            .collect();
        (found.len(), answers.answer(&found, now))
    }

    #[test]
    fn a_list_drawn_again_and_again_is_checked_once() {
        let (mut answers, start, files) = (Answers::default(), Instant::now(), paths(100));
        assert_eq!(draw(&mut answers, &files, start), [true; 100]);
        assert_eq!(check(&mut answers, &[], start), (100, false));
        for frame in 1..=100 {
            draw(&mut answers, &files, start + FRAME * frame);
            assert!(!answers.any_due());
        }
    }

    #[test]
    fn a_missing_file_changes_the_drawing_once() {
        let (mut answers, start) = (Answers::default(), Instant::now());
        assert!(answers.ask("/a", start));
        assert_eq!(check(&mut answers, &["/a"], start), (1, true));
        assert!(!answers.ask("/a", start + FRAME));
        assert!(!answers.any_due());
        let later = start + FRESH;
        assert!(!answers.ask("/a", later));
        assert_eq!(check(&mut answers, &["/a"], later), (1, false));
    }

    #[test]
    fn an_old_answer_stands_until_the_new_one() {
        let (mut answers, start) = (Answers::default(), Instant::now());
        answers.ask("/a", start);
        check(&mut answers, &["/a"], start);
        let later = start + FRESH;
        assert!(!answers.ask("/a", later));
        assert_eq!(check(&mut answers, &[], later), (1, true));
        assert!(answers.ask("/a", later + FRAME));
    }

    #[test]
    fn a_file_has_one_check_at_a_time() {
        let (mut answers, start) = (Answers::default(), Instant::now());
        answers.ask("/slow", start);
        answers.ask("/slow", start);
        assert_eq!(answers.take_due(), ["/slow"]);
        for tick in 1..10 {
            assert!(answers.ask("/slow", start + FRESH * tick));
            assert!(!answers.any_due());
        }
    }

    #[test]
    fn an_empty_path_is_missing_without_a_check() {
        let mut answers = Answers::default();
        assert!(!answers.ask("", Instant::now()));
        assert!(!answers.any_due());
    }

    #[test]
    fn a_finished_download_does_not_inherit_its_paths_last_file() {
        let (mut answers, start) = (Answers::default(), Instant::now());
        answers.ask("/a", start);
        check(&mut answers, &["/a"], start);
        answers.arriving("again");
        assert!(!answers.ask("/a", start + FRAME));
        answers.arrived("again", "/a");
        assert!(answers.ask("/a", start + FRAME));
        assert_eq!(check(&mut answers, &[], start + FRAME), (1, false));
        answers.arrived("again", "/a");
        answers.ask("/a", start + FRAME * 2);
        assert!(!answers.any_due());
    }

    #[test]
    fn a_check_begun_before_the_file_changed_is_made_again() {
        let (mut answers, start) = (Answers::default(), Instant::now());
        answers.ask("/a", start);
        let due = answers.take_due();
        answers.forget("/a");
        assert!(answers.ask("/a", start));
        assert!(!answers.any_due());
        let found: Vec<_> = due.into_iter().map(|path| (path, false)).collect();
        assert!(!answers.answer(&found, start));
        assert!(answers.ask("/a", start));
        assert_eq!(check(&mut answers, &[], start), (1, false));
    }

    #[test]
    fn a_list_past_the_limit_settles() {
        let (mut answers, start, files) = (Answers::default(), Instant::now(), paths(KEPT + 50));
        for tick in 0..5 {
            let now = start + FRESH * tick;
            assert!(draw(&mut answers, &files, now).iter().all(|there| *there));
            assert_eq!(check(&mut answers, &[], now), (KEPT, false));
            draw(&mut answers, &files, now + FRAME);
            assert!(!answers.any_due());
        }
    }

    #[test]
    fn files_no_longer_drawn_make_room() {
        let (mut answers, start) = (Answers::default(), Instant::now());
        draw(&mut answers, &paths(KEPT), start);
        check(&mut answers, &[], start);
        let later = start + FRESH;
        answers.ask("/new", later);
        assert_eq!(check(&mut answers, &["/new"], later), (1, true));
        assert!(!answers.ask("/new", later));
    }
}
