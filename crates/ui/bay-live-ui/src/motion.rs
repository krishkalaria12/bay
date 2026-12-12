//! Each window's folder folds; the geometry and timing are bay-live's, the clock is the app's.

use bay_live::motion::LayoutMotion;
use bay_live::rows::{BlockLayout, BlockRow};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

thread_local! {
    static RUNS: RefCell<HashMap<(String, String), LayoutMotion>> = RefCell::default();
    static REDUCED: Cell<bool> = const { Cell::new(false) };
}

pub fn reduce_motion(reduced: bool) {
    REDUCED.set(reduced);
}

pub fn layout(window: &str, folder: &str, target: BlockLayout) -> BlockLayout {
    let now = bay_widgets::clock::now();
    RUNS.with_borrow_mut(|runs| {
        let run = runs
            .entry((window.to_owned(), folder.to_owned()))
            .or_insert_with(|| LayoutMotion::new(target.clone()));
        let completing = super::read(|s| {
            s.completing
                .get(folder)
                .is_some_and(|items| !items.is_empty())
        });
        run.retarget(
            target,
            now,
            if REDUCED.get() {
                0.
            } else if completing {
                0.36
            } else {
                0.15
            },
        );
        run.sample(now)
    })
}

pub fn opacity(window: &str, folder: &str, row: &BlockRow) -> f32 {
    RUNS.with_borrow(|runs| {
        runs.get(&(window.to_owned(), folder.to_owned()))
            .map_or(1., |r| r.opacity(row, bay_widgets::clock::now()))
    })
}

pub fn moving(window: &str) -> bool {
    RUNS.with_borrow(|runs| {
        runs.iter().any(|((w, folder), run)| {
            w == window
                && (run.moving(bay_widgets::clock::now())
                    || !REDUCED.get()
                        && super::read(|s| {
                            s.completing
                                .get(folder)
                                .is_some_and(|items| !items.is_empty())
                        }))
        })
    })
}

pub fn prune(b: &bay_state::Browser, state: &bay_live::LiveState) {
    RUNS.with_borrow_mut(|runs| {
        runs.retain(|(window, folder), _| {
            b.windows.contains_key(window) && state.folders.contains_key(folder)
        })
    });
}
