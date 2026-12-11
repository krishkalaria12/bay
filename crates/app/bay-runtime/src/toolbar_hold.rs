//! ToolbarButton's450ms history long press, with Pressability's10pt movement cancellation.
#[derive(Clone, Copy)]
pub struct Hold {
    at: f64,
    x: f64,
    y: f64,
    down: bool,
    fired: bool,
}
impl Hold {
    pub fn new(x: f64, y: f64, now: f64) -> Self {
        Self {
            at: now,
            x,
            y,
            down: true,
            fired: false,
        }
    }
    pub fn travel(&mut self, x: f64, y: f64) {
        if (x - self.x).hypot(y - self.y) > 10. {
            self.down = false;
        }
    }
    pub fn release(&mut self) {
        self.down = false;
    }
    pub fn fire(&mut self, now: f64) -> bool {
        if !self.down || self.fired || now < self.at + 0.45 {
            return false;
        }
        self.fired = true;
        true
    }
    pub fn fired(&self) -> bool {
        self.fired
    }
}
