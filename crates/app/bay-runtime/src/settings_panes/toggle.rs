//! Settings Toggle's retained shared value and 160 ms cubic ease-out.

#[derive(Clone, Copy, Debug)]
pub struct Toggle {
    pub from: f64,
    pub to: f64,
    pub start: f64,
    pub generation: u64,
}

impl Toggle {
    pub const SECONDS: f64 = 0.16;

    pub fn new(on: bool) -> Self {
        let value = if on { 1. } else { 0. };
        Self {
            from: value,
            to: value,
            start: 0.,
            generation: 0,
        }
    }

    pub fn value(&self, now: f64) -> f64 {
        self.from
            + (self.to - self.from)
                * crate::motion::ease_out_cubic((now - self.start) / Self::SECONDS)
    }

    pub fn update(&mut self, on: bool, reduced: bool, now: f64) {
        let to = if on { 1. } else { 0. };
        if reduced {
            self.from = to;
            self.to = to;
        } else if to != self.to {
            self.from = self.value(now);
            self.to = to;
            self.start = now;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    pub fn moving(&self, now: f64) -> bool {
        self.from != self.to && now - self.start < Self::SECONDS
    }
}

/// Reanimated's interpolateColor RGB default: gamma 2.2, rounded to an 8-bit channel.
pub fn color_channel(from: f32, to: f32, progress: f32) -> f32 {
    let linear = from.powf(2.2) + (to.powf(2.2) - from.powf(2.2)) * progress;
    (linear.max(0.).powf(1. / 2.2) * 255.).round() / 255.
}
