//! Run-loop stall accounting. The sampler marks a capture while the same turn
//! is still busy. Resolving its module offsets can finish after the turn ends.
use bay_telemetry::perf;
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
    time::Instant,
};

type Sample = Arc<OnceLock<Vec<Value>>>;

struct Busy {
    since: Instant,
    activity: &'static str,
    epoch: Option<u64>,
    sample: Option<Sample>,
}

pub struct Stall {
    pub duration: u64,
    pub activity: &'static str,
    pub epoch: Option<u64>,
    sample: Option<Sample>,
}

impl Stall {
    pub fn capture_status(&self) -> &'static str {
        if self.sample.is_none() {
            "missed"
        } else if self.frames().is_empty() {
            "empty"
        } else {
            "captured"
        }
    }

    pub fn frames(&self) -> &[Value] {
        self.sample
            .as_ref()
            .and_then(|s| s.get())
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

#[derive(Default)]
pub struct Watch {
    pub epoch: Option<u64>,
    busy: Option<Busy>,
    completed: VecDeque<Stall>,
}

impl Watch {
    pub fn start(&mut self, since: Instant, activity: &'static str) {
        self.busy = Some(Busy {
            since,
            activity,
            epoch: self.epoch,
            sample: None,
        });
    }

    pub fn since(&self) -> Option<Instant> {
        self.busy.as_ref().map(|b| b.since)
    }

    pub fn unsampled(&self) -> Option<Instant> {
        self.busy
            .as_ref()
            .filter(|b| b.sample.is_none())
            .map(|b| b.since)
    }

    /// Keep the innermost activity at capture time, even as scopes unwind.
    pub fn replace_activity(&mut self, activity: &'static str) -> Option<&'static str> {
        let busy = self.busy.as_mut()?;
        let previous = busy.activity;
        if busy.sample.is_none() {
            busy.activity = activity;
        }
        Some(previous)
    }

    pub fn capture(&mut self, since: Instant) -> Option<Sample> {
        let busy = self
            .busy
            .as_mut()
            .filter(|b| b.since == since && b.sample.is_none())?;
        let sample = Sample::default();
        busy.sample = Some(sample.clone());
        Some(sample)
    }

    pub fn finish(&mut self, now: Instant) {
        let Some(busy) = self.busy.take() else { return };
        let duration = now.duration_since(busy.since).as_millis() as u64;
        if perf::stall_bucket(duration).is_none() {
            return;
        }
        if self.completed.len() >= 128 {
            self.completed.pop_front();
        }
        self.completed.push_back(Stall {
            duration,
            activity: busy.activity,
            epoch: busy.epoch,
            sample: busy.sample,
        });
    }

    /// Don't block the UI on image lookups or report a partial stack.
    pub fn take_ready(&mut self) -> VecDeque<Stall> {
        if let Some(i) = self
            .completed
            .iter()
            .position(|s| s.sample.as_ref().is_some_and(|v| v.get().is_none()))
        {
            self.completed.drain(..i).collect()
        } else {
            std::mem::take(&mut self.completed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn offsets_can_arrive_after_finish_without_moving_to_a_new_turn_or_consent_period() {
        let start = Instant::now();
        let end = start + Duration::from_millis(410);
        let mut watch = Watch {
            epoch: Some(1),
            ..Watch::default()
        };
        watch.start(start, "main");
        assert_eq!(watch.replace_activity("sync"), Some("main"));
        let sample = watch.capture(start).unwrap();
        assert!(watch.unsampled().is_none());
        watch.replace_activity("main");
        watch.finish(end);
        watch.epoch = Some(2);
        watch.start(end, "other");
        assert!(watch.capture(start).is_none());
        assert_eq!(watch.unsampled(), Some(end));
        assert!(watch.take_ready().is_empty());
        sample.set(vec![json!({"offset": 42})]).unwrap();
        let mut stalls = watch.take_ready();
        let stall = stalls.pop_front().unwrap();
        assert_eq!(
            (stall.duration, stall.activity, stall.epoch),
            (410, "sync", Some(1))
        );
        assert_eq!(stall.frames(), &[json!({"offset": 42})]);
        assert_eq!(stall.capture_status(), "captured");
        assert!(stalls.is_empty());
        watch.finish(end + Duration::from_millis(420));
        let next = watch.take_ready().pop_front().unwrap();
        assert_eq!(next.epoch, Some(2));
        assert!(next.frames().is_empty());
        assert_eq!(next.capture_status(), "missed");
        watch.start(end, "unresolved");
        watch.capture(end).unwrap().set(Vec::new()).unwrap();
        watch.finish(end + Duration::from_millis(450));
        assert_eq!(
            watch.take_ready().pop_front().unwrap().capture_status(),
            "empty"
        );
    }

    #[test]
    fn short_turns_are_ignored_and_unresolved_history_is_bounded() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.start(start, "fast");
        watch.finish(start + Duration::from_millis(249));
        assert!(watch.take_ready().is_empty());
        watch.start(start, "slow");
        let sample = watch.capture(start).unwrap();
        watch.finish(start + Duration::from_secs(1));
        for n in 1..=128 {
            let turn = start + Duration::from_secs(n);
            watch.start(turn, "later");
            watch.finish(turn + Duration::from_millis(250));
        }
        let ready = watch.take_ready();
        assert_eq!(ready.len(), 128);
        assert!(ready.iter().all(|s| s.activity == "later"));
        sample.set(Vec::new()).unwrap();
        assert!(watch.take_ready().is_empty());
    }
}
