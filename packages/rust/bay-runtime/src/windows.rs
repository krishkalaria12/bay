//! The platform's windows, matched to the store's (lib/nativeWindows.ts, lib/shellService.ts syncWindows): what to open,
//! close, retitle, refocus, and which engine profile each shows.

use bay_state::Browser;

/// A window to open, placed as the store has it.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowSpec {
    pub id: String,
    /// The engine profile its pages are (a Chrome-hosted window keeps a Browser per profile it shows).
    pub profile: String,
    pub incognito: bool,
    /// Little Bay: opens centred at `small_size`.
    pub small: bool,
    pub small_size: Option<[f64; 2]>,
    /// macOS's global frame (origin bottom-left); none for a window to cascade from the frontmost one.
    pub frame: Option<[f64; 4]>,
    pub title: String,
    /// Made key once it shows.
    pub focus: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WindowOp {
    Open(WindowSpec),
    Close {
        id: String,
    },
    Title {
        id: String,
        title: String,
    },
    /// The window shows `profile`'s pages now; `neighbours` are the spaces' beside it, made ready for a swipe.
    Profile {
        id: String,
        profile: String,
        neighbours: Vec<String>,
    },
    Focus {
        id: String,
    },
}

struct Open {
    id: String,
    title: String,
    profile: String,
    neighbours: Vec<String>,
}

/// The windows the platform has, as this side opened them.
#[derive(Default)]
pub struct Windows {
    open: Vec<Open>,
    /// The window the platform has key, as last asked for or reported.
    focused: Option<String>,
}

impl Windows {
    pub fn is_open(&self, id: &str) -> bool {
        self.open.iter().any(|w| w.id == id)
    }

    /// What the platform must do so its windows are the store's. The focused window opens last, so it comes to front.
    pub fn plan(&mut self, b: &Browser) -> Vec<WindowOp> {
        let mut ops = Vec::new();
        let focused =
            b.ui.focused_window_id
                .clone()
                .filter(|id| b.windows.contains_key(id));
        let mut order: Vec<&String> = b
            .window_order
            .iter()
            .filter(|id| Some(*id) != focused.as_ref())
            .collect();
        if let Some(focused) = &focused {
            order.push(focused);
        }
        self.open.retain(|w| {
            let keep = b.windows.contains_key(&w.id);
            if !keep {
                ops.push(WindowOp::Close { id: w.id.clone() });
            }
            keep
        });
        if self
            .focused
            .as_ref()
            .is_some_and(|f| !self.open.iter().any(|w| w.id == *f))
        {
            self.focused = None;
        }
        for id in order {
            let Some(w) = b.windows.get(id) else {
                continue;
            };
            let title = b.window_title(id);
            let (profile, neighbours) = profiles(b, id);
            match self.open.iter_mut().find(|o| o.id == *id) {
                Some(open) => {
                    if open.title != title {
                        open.title.clone_from(&title);
                        ops.push(WindowOp::Title {
                            id: id.clone(),
                            title,
                        });
                    }
                    if open.profile != profile || open.neighbours != neighbours {
                        open.profile.clone_from(&profile);
                        open.neighbours.clone_from(&neighbours);
                        ops.push(WindowOp::Profile {
                            id: id.clone(),
                            profile,
                            neighbours,
                        });
                    }
                }
                None => {
                    let small = w.is_small();
                    ops.push(WindowOp::Open(WindowSpec {
                        id: id.clone(),
                        profile: profile.clone(),
                        incognito: w.incognito,
                        small,
                        small_size: small.then(|| little_bay_size(b)).flatten(),
                        frame: placement(w),
                        title: title.clone(),
                        focus: Some(id) == focused.as_ref(),
                    }));
                    if !neighbours.is_empty() {
                        ops.push(WindowOp::Profile {
                            id: id.clone(),
                            profile: profile.clone(),
                            neighbours: neighbours.clone(),
                        });
                    }
                    self.open.push(Open {
                        id: id.clone(),
                        title,
                        profile,
                        neighbours,
                    });
                    if Some(id) == focused.as_ref() {
                        self.focused = Some(id.clone());
                    }
                }
            }
        }
        if let Some(focused) = focused
            && self.focused.as_ref() != Some(&focused)
        {
            self.focused = Some(focused.clone());
            ops.push(WindowOp::Focus { id: focused });
        }
        ops
    }

    /// The platform made the window key (a click, ⌘`): the store follows, and nothing is sent back.
    pub fn focused(&mut self, b: &mut Browser, id: &str) {
        if !self.is_open(id) {
            return;
        }
        self.focused = Some(id.to_owned());
        b.set_focused_window(id);
    }

    /// The user moved or sized the window.
    pub fn moved(&self, b: &mut Browser, id: &str, frame: [f64; 4]) {
        if self.is_open(id) {
            b.set_window_frame(id, frame);
        }
    }

    /// The platform closed the window (its close button, ⌘W on its last tab is the store's): the store closes it too,
    /// unless the app is quitting, when the session keeps it.
    pub fn closed(&mut self, b: &mut Browser, id: &str, quitting: bool) {
        self.open.retain(|w| w.id != id);
        if self.focused.as_deref() == Some(id) {
            self.focused = None;
        }
        if !quitting {
            b.close_window(id);
        }
    }
}

/// The window's profile, and its neighbours' (the spaces before and after its own) for a swipe (WindowProfile.tsx).
fn profiles(b: &Browser, window_id: &str) -> (String, Vec<String>) {
    let Some(w) = b.windows.get(window_id) else {
        return (String::new(), Vec::new());
    };
    let profile = b.engine_profile(&w.space_id);
    let at = if w.incognito {
        None
    } else {
        b.space_order.iter().position(|id| *id == w.space_id)
    };
    let neighbours = at
        .map(|at| {
            [at.checked_sub(1), Some(at + 1)]
                .into_iter()
                .flatten()
                .filter_map(|i| b.space_order.get(i))
                .map(|id| b.engine_profile(id))
                .collect()
        })
        .unwrap_or_default();
    (profile, neighbours)
}

/// macOS places windows in global coordinates: a saved frame is used as is (store/windowPlacement.ts).
fn placement(w: &bay_state::model::BrowserWindow) -> Option<[f64; 4]> {
    w.frame
        .map(|f| f.map(|v| v.0))
        .filter(|f| f[2] > 0.0 && f[3] > 0.0)
}

fn little_bay_size(b: &Browser) -> Option<[f64; 2]> {
    let size = b.settings.value("littleBaySize")?.as_array()?;
    match size.as_slice() {
        [w, h] => Some([w.as_f64()?, h.as_f64()?]),
        _ => None,
    }
}

/// Tabs dragged out of their window and let go at `x`, `y` (points from its content's top-left; windowDrop.ts
/// dropTabsOutside): over another of the app's windows they move there; elsewhere they open in a new window whose top
/// left is near the pointer, the size of theirs. A private window keeps its tabs, as does one whose every tab went.
/// The window they're in now.
pub fn drop_tabs_outside(
    b: &mut bay_state::Browser,
    tab_ids: &[String],
    source: &str,
    x: f64,
    y: f64,
) -> Option<String> {
    use bay_state::number::JsNumber;
    let from = b.windows.get(source)?;
    if from.incognito || tab_ids.is_empty() {
        return None;
    }
    let frame = from.frame.map(|f| f.map(|v| v.0));
    // AppKit's screen points, from the bottom-left.
    let point = frame.map(|[fx, fy, _, height]| (fx + x, fy + height - y));
    let over = point.and_then(|(px, py)| {
        b.ui.focus_order.iter().find(|id| {
            *id != source
                && b.windows.get(*id).is_some_and(|w| {
                    !w.incognito
                        && !w.is_small()
                        && w.frame.is_some_and(|[fx, fy, fw, fh]| {
                            px >= fx.0 && px <= fx.0 + fw.0 && py >= fy.0 && py <= fy.0 + fh.0
                        })
                })
        })
    });
    if let Some(over) = over.cloned() {
        b.move_tabs_to_window(tab_ids, Some(&over));
        return Some(over);
    }
    if b.view_tab_ids(source, None)
        .iter()
        .all(|id| tab_ids.contains(id))
    {
        return None;
    }
    let space_id = b.tabs.get(tab_ids.first()?)?.space_id.clone();
    let (width, height) = frame.map_or((1200., 800.), |[_, _, w, h]| (w, h));
    let frame = point.map(|(px, py)| {
        [
            JsNumber((px - 90.).round()),
            JsNumber((py - height + 70.).round()),
            JsNumber(width),
            JsNumber(height),
        ]
    });
    Some(
        b.create_window(bay_state::store::CreateWindow {
            space_id: Some(space_id),
            tab_ids: tab_ids.to_vec(),
            frame,
            size: frame
                .is_none()
                .then_some([JsNumber(width), JsNumber(height)]),
            ..Default::default()
        }),
    )
}
