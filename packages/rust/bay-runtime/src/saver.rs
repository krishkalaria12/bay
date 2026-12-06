//! Saving the session as the store changes (lib/persist.ts): a change is written once the store has been quiet for
//! SAVE_DELAY_MS, and at once on quit. The same document is never written twice.

use bay_state::{Browser, DataDir};

/// lib/constants.ts SAVE_DELAY_MS.
pub const SAVE_DELAY_MS: f64 = 800.0;

pub struct Saver {
    dir: DataDir,
    /// When the store last changed, while a save waits (ms, the store's clock).
    changed_at: Option<f64>,
    last: Option<String>,
}

impl Saver {
    pub fn new(dir: DataDir) -> Self {
        Self {
            dir,
            changed_at: None,
            last: None,
        }
    }

    pub fn dir(&self) -> &DataDir {
        &self.dir
    }

    /// The store changed: a save is due once it's quiet.
    pub fn changed(&mut self, b: &Browser) {
        self.changed_at = Some(b.now());
    }

    /// Whether a save waits.
    pub fn pending(&self) -> bool {
        self.changed_at.is_some()
    }

    /// When the waiting save is due (the store's clock), if one waits.
    pub fn due_at(&self) -> Option<f64> {
        self.changed_at.map(|at| at + SAVE_DELAY_MS)
    }

    /// Saves if the store has been quiet long enough. Returns whether it wrote.
    pub fn tick(&mut self, b: &Browser) -> Result<bool, bay_state::DocumentError> {
        match self.changed_at {
            Some(at) if b.now() - at >= SAVE_DELAY_MS => self.flush(b),
            _ => Ok(false),
        }
    }

    /// Saves now (quitting), if anything changed since the last save.
    pub fn flush(&mut self, b: &Browser) -> Result<bool, bay_state::DocumentError> {
        self.changed_at = None;
        let session = b.to_session();
        let json = session.to_json()?;
        if self.last.as_deref() == Some(json.as_str()) {
            return Ok(false);
        }
        session.save(&self.dir)?;
        self.last = Some(json);
        Ok(true)
    }
}
