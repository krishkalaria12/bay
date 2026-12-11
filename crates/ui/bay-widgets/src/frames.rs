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
