//! A renderer restart only succeeds once the replacement draws a frame.

use super::lock;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const DRAW_TIMEOUT_MS: i64 = 8_000;
const WINDOW_MS: i64 = 60_000;
const ATTEMPTS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RendererAction {
    Retry,
    Reload,
    Wait,
    Ignore,
    Recovered,
}

#[derive(Debug, uniffi::Record)]
pub struct RendererStep {
    pub action: RendererAction,
    pub token: i64,
    pub delay_ms: i64,
}

#[derive(Default)]
struct Recovery {
    token: i64,
    deadline: Option<i64>,
    attempts: VecDeque<i64>,
    manual: bool,
}

impl Recovery {
    fn step(&self, action: RendererAction, delay_ms: i64) -> RendererStep {
        RendererStep {
            action,
            token: self.token,
            delay_ms,
        }
    }

    fn lost(&mut self, safe: bool, now: i64) -> RendererStep {
        self.token = self.token.wrapping_add(1);
        self.attempts
            .retain(|&start| now.saturating_sub(start) < WINDOW_MS);
        if !safe || self.manual || self.attempts.len() >= ATTEMPTS {
            self.manual = true;
            self.deadline = None;
            return self.step(RendererAction::Reload, 0);
        }
        self.attempts.push_back(now);
        self.deadline = Some(now.saturating_add(DRAW_TIMEOUT_MS));
        self.step(RendererAction::Retry, DRAW_TIMEOUT_MS)
    }
}

/// One recovery controller per page. Only an explicit new navigation or
/// user-initiated reload should call navigate, never an automatic retry.
#[derive(Default, uniffi::Object)]
pub struct RendererRecovery {
    state: Mutex<Recovery>,
}

#[uniffi::export]
impl RendererRecovery {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn navigate(&self) {
        let mut state = lock(&self.state);
        *state = Recovery {
            token: state.token.wrapping_add(1),
            ..Recovery::default()
        };
    }

    /// The host must rule out replaying a form submission before declaring a
    /// request safe. A failed safety check latches until explicit navigation.
    pub fn lost(&self, safe: bool, now: i64) -> RendererStep {
        lock(&self.state).lost(safe, now)
    }

    pub fn check(&self, token: i64, drew: bool, now: i64) -> RendererStep {
        let mut state = lock(&self.state);
        let Some(deadline) = state.deadline.filter(|_| token == state.token) else {
            return state.step(RendererAction::Ignore, 0);
        };
        if now >= deadline {
            return state.lost(true, now);
        }
        if drew {
            state.deadline = None;
            return state.step(RendererAction::Recovered, 0);
        }
        state.step(RendererAction::Wait, deadline.saturating_sub(now))
    }
}
