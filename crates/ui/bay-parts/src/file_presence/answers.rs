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
