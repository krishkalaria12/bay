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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fires_once_at450ms_and_cancels_on_release_or_movement() {
        let mut h = Hold::new(0., 0., 1.);
        assert!(!h.fire(1.449));
        assert!(h.fire(1.45));
        assert!(!h.fire(2.));
        h.release();
        assert!(h.fired());
        let mut h = Hold::new(0., 0., 1.);
        h.travel(10.1, 0.);
        assert!(!h.fire(2.));
        let mut h = Hold::new(0., 0., 1.);
        h.release();
        assert!(!h.fire(2.));
    }
}
