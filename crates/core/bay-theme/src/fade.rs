//! The window's colours going from one page's to the next: another tab or a page that has loaded changes them all at
//! once, so they cross over.

use std::rc::Rc;

use crate::Theme;
use crate::design::motion;

/// What a window showed, and the look it's coming from.
#[derive(Default)]
pub struct PageFade {
    /// The space and the look last asked for.
    last: Option<(String, Rc<Theme>)>,
    from: Option<(Rc<Theme>, f64)>,
}

impl PageFade {
    /// The look to draw at `now` where `theme` is the one for `space`. Only another page's colour fades: a look being
    /// edited follows the pointer, and spaces cross over on their own. `still` is Reduce Motion, or a space on its way.
    pub fn frame(&mut self, space: &str, theme: Rc<Theme>, now: f64, still: bool) -> Rc<Theme> {
        let kind = |t: &Theme| (t.dark, t.glass, t.contrast);
        match &self.last {
            Some((was_in, was)) if !still && was_in == space && kind(was) == kind(&theme) => {
                if was.page != theme.page {
                    self.from = self.shown(now).map(|shown| (shown, now));
                }
            }
            _ => self.from = None,
        }
        self.last = Some((space.to_owned(), theme.clone()));
        self.shown(now).unwrap_or(theme)
    }

    pub fn moving(&self, now: f64) -> bool {
        self.left(now) > 0.
    }

    /// How much of the look it's coming from is left, from 1 to 0.
    fn left(&self, now: f64) -> f64 {
        self.from.as_ref().map_or(0., |(_, at)| {
            let left = 1. - ((now - at) / motion::TRAVEL).clamp(0., 1.);
            left * left * (3. - 2. * left)
        })
    }

    fn shown(&self, now: f64) -> Option<Rc<Theme>> {
        let (_, theme) = self.last.as_ref()?;
        let mut theme = theme.clone();
        let left = self.left(now);
        if left > 0.
            && let Some((from, _)) = &self.from
        {
            Rc::make_mut(&mut theme).blend_backdrop(from, left);
        }
        Some(theme)
    }
}
