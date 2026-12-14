//! Recovery of an individual web page. Host-window recovery is independent.
use bay_core::lifecycle::{RendererAction, RendererRecovery, RendererStep};

#[derive(Default)]
pub struct Recovery {
    budget: RendererRecovery,
    pending: Option<Pending>,
}

struct Pending {
    url: String,
    deadline: f64,
    token: i64,
    loading: bool,
    probe: Option<u64>,
}

impl Recovery {
    /// The host only supplies a URL for a committed page that can be fetched without
    /// replaying form data. Older hosts and different or pending addresses fail closed.
    pub fn start(&mut self, now: f64, url: &str, retry_url: Option<&str>) -> bool {
        let safe =
            matches!(url.split_once("://"), Some(("http" | "https", _))) && retry_url == Some(url);
        let step = self.budget.lost(safe, now as i64);
        self.schedule(now, url, step)
    }

    fn schedule(&mut self, now: f64, url: &str, step: RendererStep) -> bool {
        self.pending = (step.action == RendererAction::Retry).then(|| Pending {
            url: url.to_owned(),
            deadline: now + step.delay_ms as f64,
            token: step.token,
            loading: false,
            probe: None,
        });
        self.pending.is_some()
    }

    /// Retry only the exact URL already accepted by the host, never a redirect or user navigation.
    pub fn retry_stalled(&mut self, now: f64, url: &str) -> bool {
        let Some(pending) = self.pending.as_ref() else {
            return false;
        };
        if now < pending.deadline {
            return false;
        }
        if pending.url != url {
            self.navigate();
            return false;
        }
        let step = self.budget.check(pending.token, false, now as i64);
        self.schedule(now, url, step)
    }

    pub fn navigate(&mut self) {
        self.pending = None;
        self.budget.navigate();
    }

    pub fn deadline(&self) -> Option<f64> {
        Some(self.pending.as_ref()?.deadline)
    }

    pub fn cancel(&mut self) -> bool {
        self.pending.take().is_some()
    }

    /// Ask only the replacement document for a frame, never an old title/status
    /// report or a later navigation. The host also checks the live view's token.
    pub fn probe(&mut self, url: &str, loading: bool, epoch: u64) -> bool {
        let Some(pending) = &mut self.pending else {
            return false;
        };
        if !url.is_empty() && url != pending.url || pending.probe.is_some_and(|old| old != epoch) {
            self.navigate();
            return false;
        }
        if loading {
            pending.loading = true;
            return false;
        }
        if !pending.loading || url.is_empty() || pending.probe.is_some() {
            return false;
        }
        pending.probe = Some(epoch);
        true
    }

    pub fn drawn(&mut self, now: f64, epoch: u64) -> bool {
        if self.pending.as_ref().is_some_and(|p| {
            p.probe == Some(epoch)
                && now < p.deadline
                && self.budget.check(p.token, true, now as i64).action == RendererAction::Recovered
        }) {
            self.pending = None;
            true
        } else {
            false
        }
    }
}

/// Two animation frames span a render opportunity. Chromium must also report a paint.
/// WebKit builds without Paint Timing use the compositor's frame callbacks alone.
pub const DRAW_CHECK: &str = r#"
requestAnimationFrame(() => requestAnimationFrame(() => {
  const painted = !window.PerformanceObserver?.supportedEntryTypes?.includes("paint") ||
    performance.getEntriesByType("paint").length > 0;
  post("result", JSON.stringify(!!document.documentElement && painted && !document.hidden));
}));"#;
