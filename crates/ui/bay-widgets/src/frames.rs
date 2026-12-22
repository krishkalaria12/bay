//! Redraws an animation asks for at its next step, rather than every frame: a spinner that steps every eighth of a
//! second, or a title resting between slides, doesn't redraw its window at the display's rate.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{App, EntityId, Window};

thread_local! {
    /// Each view's earliest redraw waiting.
    static WAITING: RefCell<HashMap<EntityId, Instant>> = RefCell::new(HashMap::new());
}

/// The view being drawn is drawn again after `delay` (once, however often it asks before then).
pub fn redraw_after(delay: Duration, window: &Window, cx: &mut App) {
    let view = window.current_view();
    let at = Instant::now() + delay;
    let sooner = WAITING.with_borrow_mut(|waiting| {
        if waiting.get(&view).is_some_and(|due| *due <= at) {
            return false;
        }
        waiting.insert(view, at);
        true
    });
    if !sooner {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        let mine = WAITING.with_borrow_mut(|waiting| {
            let mine = waiting.get(&view) == Some(&at);
            if mine {
                waiting.remove(&view);
            }
            mine
        });
        if mine {
            cx.update(|cx| cx.notify(view));
        }
    })
    .detach();
}

/// The root view and its frame observer share one slot per window. A redraw
/// before submission replaces the sample along with the frame it describes.
#[derive(Clone, Default)]
pub struct LayoutTiming(std::rc::Rc<std::cell::Cell<[Duration; 3]>>);

impl LayoutTiming {
    pub fn begin(&self) -> RenderTiming {
        RenderTiming {
            timing: self.clone(),
            start: Instant::now(),
            sidebar: Duration::ZERO,
            content: Duration::ZERO,
        }
    }

    /// Root render (inclusive), sidebar and content, in microseconds.
    pub fn take(&self) -> [u64; 3] {
        self.0.take().map(|d| d.as_micros() as u64)
    }
}

pub struct RenderTiming {
    timing: LayoutTiming,
    start: Instant,
    sidebar: Duration,
    content: Duration,
}

impl RenderTiming {
    pub fn sidebar<T>(&mut self, build: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let value = build();
        self.sidebar += start.elapsed();
        value
    }

    pub fn content<T>(&mut self, build: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let value = build();
        self.content += start.elapsed();
        value
    }
}

impl Drop for RenderTiming {
    fn drop(&mut self) {
        self.timing
            .0
            .set([self.start.elapsed(), self.sidebar, self.content]);
    }
}
