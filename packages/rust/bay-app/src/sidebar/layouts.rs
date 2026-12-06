//! The sidebar's layouts, kept between frames while what they're made from stays the same: the store (its revision),
//! the window and space, the width, the address field, and what lives outside the store (live folders' blocks, Finder
//! files and the divider's Tidy buttons). A keystroke or an animation frame reads them instead of laying out every row.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use bay_runtime::local_files::FileRow;
use bay_runtime::sidebar::SidebarLayout;

use crate::app::Shell;

/// More than this many kept layouts (closed windows' among them) and they're all dropped.
const KEPT: usize = 32;

/// What a layout reads from outside the store.
#[derive(Clone, PartialEq)]
struct Outside {
    field: bool,
    live: Vec<(String, f64)>,
    files: Vec<FileRow>,
    buttons: bool,
}

#[derive(PartialEq)]
struct Inputs {
    revision: u64,
    width: u64,
    outside: Outside,
}

type Key = (String, Option<String>, bool);
type Shown = (String, Option<String>);

thread_local! {
    static KEPT_LAYOUTS: RefCell<HashMap<Key, (Inputs, Rc<SidebarLayout>)>> = RefCell::new(HashMap::new());
    /// While a sidebar draws: what it read from outside the store, by window and space, read once for the draw.
    static DRAWING: RefCell<Option<HashMap<Shown, (u64, Outside)>>> = const { RefCell::new(None) };
}

/// A sidebar's draw: its layouts read the live folders, Finder files and Tidy buttons once (they can't change while it
/// draws). Ends when dropped.
pub struct Drawing(());

impl Drawing {
    pub fn begin() -> Self {
        DRAWING.set(Some(HashMap::new()));
        Self(())
    }
}

impl Drop for Drawing {
    fn drop(&mut self) {
        DRAWING.set(None);
    }
}

fn outside(shell: &Shell, window_id: &str, space_id: Option<&str>) -> Outside {
    let read = || {
        let b = &shell.store;
        Outside {
            field: super::field_shown(b, window_id),
            live: crate::live::sidebar_blocks(b, window_id, space_id),
            files: crate::desktop::files::rows(b, window_id, space_id),
            buttons: crate::tidy::divider::has_buttons(b, window_id, space_id),
        }
    };
    let shown = (window_id.to_owned(), space_id.map(str::to_owned));
    let revision = shell.revision();
    let found = DRAWING.with_borrow(|drawing| {
        drawing
            .as_ref()?
            .get(&shown)
            .filter(|(at, _)| *at == revision)
            .map(|(_, outside)| outside.clone())
    });
    found.unwrap_or_else(|| {
        let outside = read();
        DRAWING.with_borrow_mut(|drawing| {
            if let Some(drawing) = drawing {
                drawing.insert(shown, (revision, outside.clone()));
            }
        });
        outside
    })
}

/// The window's rows for its space (or `space_id`'s), as `super::sidebar_layout` lays them out; `expanded` gives the
/// natural heights inside folds (`sidebar_layout_expanded`).
pub fn layout(
    shell: &Shell,
    window_id: &str,
    space_id: Option<&str>,
    inner_width: f64,
    expanded: bool,
) -> Rc<SidebarLayout> {
    let b = &shell.store;
    let inputs = Inputs {
        revision: shell.revision(),
        width: inner_width.to_bits(),
        outside: outside(shell, window_id, space_id),
    };
    let key = (window_id.to_owned(), space_id.map(str::to_owned), expanded);
    if let Some(found) = KEPT_LAYOUTS.with_borrow(|kept| {
        kept.get(&key)
            .filter(|(kept, _)| *kept == inputs)
            .map(|(_, layout)| layout.clone())
    }) {
        return found;
    }
    let build = if expanded {
        bay_runtime::sidebar::sidebar_layout_expanded
    } else {
        bay_runtime::sidebar::sidebar_layout_files
    };
    let mut layout = build(
        b,
        window_id,
        space_id,
        inner_width,
        inputs.outside.field,
        &inputs.outside.live,
        &inputs.outside.files,
    );
    if inputs.outside.buttons {
        layout.add_room_under("divider", crate::tidy::divider::BUTTONS_GAP);
    }
    let layout = Rc::new(layout);
    KEPT_LAYOUTS.with_borrow_mut(|kept| {
        if kept.len() >= KEPT && !kept.contains_key(&key) {
            kept.clear();
        }
        kept.insert(key, (inputs, layout.clone()));
    });
    layout
}
