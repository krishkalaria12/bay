//! The toolbar that collapses while reading (toolbar/autoHide.ts and AutoHideToolbar.tsx). The page gains its taller
//! viewport once per document; showing and hiding afterward translate it instead of resizing a WebGL canvas.

use crate::motion::Tween;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Shown,
    Collapsed,
    Peek,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub mode: Mode,
    /// 0 is the full band, 1 the twenty-point strip.
    pub bar: f64,
    pub fade: f64,
    /// 0 is under the full bar, 1 under the strip. Peeking keeps the page there.
    pub page: f64,
    pub tall: bool,
    pub moving: bool,
}

#[derive(Clone, Debug)]
pub struct Toolbar {
    doc: Option<String>,
    down: bool,
    peek: bool,
    mode: Mode,
    tall: bool,
    page: Tween,
    bar: Tween,
    fade: Tween,
}

impl Default for Toolbar {
    fn default() -> Self {
        Self {
            doc: None,
            down: false,
            peek: false,
            mode: Mode::Shown,
            tall: false,
            page: Tween::still(0.),
            bar: Tween::still(0.),
            fade: Tween::still(0.),
        }
    }
}

impl Toolbar {
    /// Only the page script's three states count; a scroll also ends a hover peek.
    pub fn scroll(&mut self, state: &str) -> bool {
        let down = match state {
            "down" => true,
            "up" | "top" => false,
            _ => return false,
        };
        let changed = self.down != down || self.peek;
        self.down = down;
        self.peek = false;
        changed
    }

    pub fn reveal(&mut self) {
        self.down = false;
        self.peek = false;
    }

    pub fn peek(&mut self, on: bool) {
        self.peek = on;
    }

    pub fn moving(&self, now: f64) -> bool {
        !self.bar.done(now) || !self.page.done(now) || !self.fade.done(now)
    }

    pub fn frame(
        &mut self,
        url: &str,
        enabled: bool,
        needs_bar: bool,
        reduced: bool,
        now: f64,
    ) -> Frame {
        let doc = url.split('#').next().unwrap_or(url);
        if self.doc.as_deref().is_some_and(|old| old != doc) {
            *self = Self {
                doc: Some(doc.to_owned()),
                ..Default::default()
            };
        } else if self.doc.is_none() {
            self.doc = Some(doc.to_owned());
        }
        let mode = if !enabled || url.is_empty() || !self.down || needs_bar {
            Mode::Shown
        } else if self.peek {
            Mode::Peek
        } else {
            Mode::Collapsed
        };
        let collapsed = mode != Mode::Shown;
        let hidden = mode == Mode::Collapsed;
        if !enabled {
            self.tall = false;
        } else if collapsed {
            self.tall = true;
        }
        if mode != self.mode {
            let was_collapsed = self.mode != Mode::Shown;
            let show = !collapsed;
            let duration = if show { 0.2 } else { 0.15 };
            let curve = if show {
                [0.215, 0.61, 0.355, 1.]
            } else {
                [0.25, 0.46, 0.45, 0.94]
            };
            if was_collapsed != collapsed {
                self.page
                    .to(if collapsed { 1. } else { 0. }, duration, curve, now, 0.);
            }
            let target = if hidden { 1. } else { 0. };
            if mode == Mode::Peek {
                self.fade = Tween::still(0.);
            } else {
                self.fade.to(target, duration, curve, now, 0.);
            }
            if reduced {
                self.page = Tween::still(if collapsed { 1. } else { 0. });
            }
            self.bar = if reduced || mode == Mode::Peek {
                Tween::still(target)
            } else {
                self.fade
            };
            self.mode = mode;
        }
        Frame {
            mode,
            bar: self.bar.value(now).clamp(0., 1.),
            fade: self.fade.value(now).clamp(0., 1.),
            page: self.page.value(now).clamp(0., 1.),
            tall: self.tall,
            moving: self.moving(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://example.test/article";

    #[test]
    fn the_viewport_only_grows_once_per_document() {
        let mut t = Toolbar::default();
        assert!(!t.frame(URL, true, false, false, 0.).tall);
        t.scroll("down");
        let first = t.frame(URL, true, false, false, 1.);
        assert!(first.tall);
        assert_eq!(first.page, 0.);
        assert_eq!(t.frame(URL, true, false, false, 2.).page, 1.);
        t.scroll("up");
        t.frame(URL, true, false, false, 3.);
        let shown = t.frame(URL, true, false, false, 4.);
        assert!(shown.tall);
        assert_eq!(shown.page, 0.);
        assert!(
            t.frame(&format!("{URL}#section"), true, false, false, 5.)
                .tall
        );
        assert!(
            !t.frame("https://example.test/other", true, false, false, 6.)
                .tall
        );
    }
    #[test]
    fn a_peek_shows_the_bar_without_moving_the_page() {
        let mut t = Toolbar::default();
        t.frame(URL, true, false, false, 0.);
        t.scroll("down");
        t.frame(URL, true, false, false, 1.);
        t.frame(URL, true, false, false, 2.);
        t.peek(true);
        let peek = t.frame(URL, true, false, false, 3.);
        assert_eq!(peek.mode, Mode::Peek);
        assert_eq!(peek.page, 1.);
        assert_eq!(peek.bar, 0.);
        t.scroll("down");
        assert_eq!(t.frame(URL, true, false, false, 4.).mode, Mode::Collapsed);
    }
    #[test]
    fn typing_and_revealing_take_precedence_over_scroll() {
        let mut t = Toolbar::default();
        t.frame(URL, true, false, false, 0.);
        t.scroll("down");
        assert_eq!(t.frame(URL, true, true, false, 1.).mode, Mode::Shown);
        assert_eq!(t.frame(URL, true, false, false, 2.).mode, Mode::Collapsed);
        t.reveal();
        assert_eq!(t.frame(URL, true, false, false, 3.).mode, Mode::Shown);
        assert!(!t.scroll("invented"));
        t.scroll("down");
        assert_eq!(t.frame(URL, false, false, false, 4.).mode, Mode::Shown);
    }
    #[test]
    fn reduced_motion_moves_the_page_at_once_and_fades_controls() {
        let mut t = Toolbar::default();
        t.frame(URL, true, false, true, 0.);
        t.scroll("down");
        let first = t.frame(URL, true, false, true, 1.);
        assert_eq!(first.page, 1.);
        assert_eq!(first.bar, 1.);
        assert_eq!(first.fade, 0.);
        assert_eq!(t.frame(URL, true, false, true, 2.).fade, 1.);
    }
    #[test]
    fn reversing_a_hide_continues_from_its_current_position() {
        let mut t = Toolbar::default();
        t.frame(URL, true, false, false, 0.);
        t.scroll("down");
        t.frame(URL, true, false, false, 1.);
        let halfway = t.frame(URL, true, false, false, 1.06).page;
        t.scroll("up");
        let reverse = t.frame(URL, true, false, false, 1.06).page;
        assert!((halfway - reverse).abs() < 1e-9);
        assert!(halfway > 0. && halfway < 1.);
    }
}
