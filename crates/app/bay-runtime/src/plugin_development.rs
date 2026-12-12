//! Poll only the folders explicitly enrolled by an active development grant.
//! Source files are never executed in place. Each reload is a normal staged update.
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use bay_plugins::{
    files,
    grants::{AccessDiff, Approval},
    manifest::Refusal,
};

use crate::plugin_install::{self, DEVELOPMENT, Prepared};

pub const INTERVAL: Duration = Duration::from_millis(500);

/// A registration is tied to an id and a canonical directory. The approval journal
/// owns its lifetime, including uninstall, interrupted activation and release replacement.
#[derive(Clone)]
pub struct Watch {
    id: String,
    folder: PathBuf,
    pending: Option<(String, Instant)>,
    unchanged: Option<(u64, String, Instant)>,
}

impl Watch {
    pub fn registered(approvals: &Path, id: &str) -> Result<Option<Self>, Refusal> {
        let Some(source) = plugin_install::active_source(approvals, id)? else {
            return Ok(None);
        };
        let Some(path) = source.strip_prefix(DEVELOPMENT) else {
            return Ok(None);
        };
        let folder = PathBuf::from(path);
        if !folder.is_absolute() {
            return Err(Refusal("Invalid development registration".into()));
        }
        Ok(Some(Self {
            id: id.into(),
            folder,
            pending: None,
            unchanged: None,
        }))
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Require two matching digests separated by a complete debounce interval.
    /// A failed scan resets the interval so a partially written save cannot be
    /// mistaken for the previous valid one when an editor swaps files.
    pub fn poll(
        &mut self,
        root: &Path,
        approvals: &Path,
        now: Instant,
    ) -> Result<Option<Prepared>, Refusal> {
        let pending = self.pending.take();
        let grant = plugin_install::active_grant(approvals, &self.id)?
            .filter(|g| {
                g.source.strip_prefix(DEVELOPMENT).map(Path::new) == Some(self.folder.as_path())
            })
            .ok_or_else(|| Refusal("Development registration changed".into()))?;
        if self.folder.canonicalize().as_ref().ok() != Some(&self.folder) {
            return Err(Refusal("Development folder missing or moved".into()));
        }
        let stamp = files::package_stamp(&self.folder)?;
        if self
            .unchanged
            .as_ref()
            .is_some_and(|(previous, digest, checked)| {
                *previous == stamp
                    && *digest == grant.package_sha256
                    && now.saturating_duration_since(*checked) < Duration::from_secs(20)
            })
        {
            return Ok(None);
        }
        self.unchanged = None;
        let package = files::check_package(&self.folder)?;
        if package.digest == grant.package_sha256 {
            self.unchanged = Some((stamp, package.digest, now));
            return Ok(None);
        }
        let candidate = Approval::new(&package, grant.source.clone());
        if AccessDiff::between(Some(&grant), &candidate).requires_review() {
            return Err(Refusal(
                "Development identity or access changed. Run bay plugins dev again for review."
                    .into(),
            ));
        }
        let since = pending
            .filter(|(digest, _)| *digest == package.digest)
            .map_or(now, |(_, start)| start);
        if now.saturating_duration_since(since) < INTERVAL {
            self.pending = Some((package.digest, since));
            return Ok(None);
        }
        let prepared = plugin_install::prepare_development(root, approvals, &self.folder)?;
        if prepared.previous_grant() != Some(&grant)
            || prepared.baseline().is_none()
            || prepared.package_sha256() != package.digest
            || prepared.diff().requires_review()
        {
            return Err(Refusal(
                "Development files or approval changed while staging".into(),
            ));
        }
        Ok(Some(prepared))
    }
}

#[cfg(test)]
mod tests;
