//! No dev harness: what `harness.rs` leaves in a build without the `harness` feature.

use gpui::Context;

use super::Shell;

pub(super) struct Harness;

impl Harness {
    pub fn from_env() -> Self {
        Self
    }

    #[cfg(target_os = "macos")]
    pub fn watch(
        &self,
        _kick: &futures::channel::mpsc::UnboundedSender<()>,
    ) -> Option<bay_runtime::cli::watch::Watch> {
        None
    }

    pub fn poll_every(&self, _watching: bool) -> Option<f64> {
        None
    }

    pub fn saw(&self, _event: Option<&super::Inbound>, _peek: bool) {}
}

impl Shell {
    pub(super) fn poll_harness(&mut self, _cx: &mut Context<Self>) -> bool {
        false
    }
}
