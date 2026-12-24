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
    /// Requested content/window size when no origin frame is supplied (e.g. size-only popups).
    pub size: Option<[f64; 2]>,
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
                        size: window_size(w),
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

    /// The native host detached unexpectedly (e.g. GPU reset): drop the open host record while leaving the store's
    /// window intact so the next [`Self::plan`] reopens it cleanly.
    pub fn detached(&mut self, id: &str) {
        self.open.retain(|w| w.id != id);
        if self.focused.as_deref() == Some(id) {
            self.focused = None;
        }
    }
}

/// Whether this is the only window and one the session keeps (a private window and Little Bay close for good).
pub fn is_last_kept(b: &Browser, window_id: &str) -> bool {
    b.windows.len() == 1
        && b.windows
            .get(window_id)
            .is_some_and(|w| !w.incognito && !w.is_small())
}

/// The window's profile, and its neighbours' (the spaces before and after its own) for a swipe (WindowProfile.tsx).
fn profiles(b: &Browser, window_id: &str) -> (String, Vec<String>) {
    let Some(w) = b.windows.get(window_id) else {
        return (String::new(), Vec::new());
    };
    let profile = b.engine_profile(&w.space_id);
    let spaces = b.window_spaces(window_id);
    let at = spaces.iter().position(|id| *id == w.space_id);
    let neighbours = at
        .map(|at| {
            [at.checked_sub(1), Some(at + 1)]
                .into_iter()
                .flatten()
                .filter_map(|i| spaces.get(i))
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

fn window_size(w: &bay_state::model::BrowserWindow) -> Option<[f64; 2]> {
    w.size
        .map(|s| s.map(|v| v.0))
        .filter(|s| s[0] > 0.0 && s[1] > 0.0)
}

fn little_bay_size(b: &Browser) -> Option<[f64; 2]> {
    let size = b.settings.value("littleBaySize")?.as_array()?;
    match size.as_slice() {
        [w, h] => Some([w.as_f64()?, h.as_f64()?]),
        _ => None,
    }
}

/// The other main window under a source-relative pointer, in AppKit screen coordinates.
pub fn window_under_pointer(
    b: &bay_state::Browser,
    source: &str,
    x: f64,
    y: f64,
) -> Option<(String, f64, f64)> {
    let from = b.windows.get(source)?;
    if from.incognito {
        return None;
    }
    let [fx, fy, _, height] = from.frame?.map(|v| v.0);
    let (px, py) = (fx + x, fy + height - y);
    b.ui.focus_order
        .iter()
        .filter(|id| id.as_str() != source)
        .find_map(|id| {
            let w = b.windows.get(id)?;
            if w.incognito || w.is_small() {
                return None;
            }
            let [fx, fy, fw, fh] = w.frame?.map(|v| v.0);
            (px >= fx && px <= fx + fw && py >= fy && py <= fy + fh)
                .then(|| (id.clone(), px - fx, fy + fh - py))
        })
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
    drop_tabs_outside_impl(b, tab_ids, source, x, y, false)
}

/// Chromium can move a live private page into another frame of that same session.
/// Existing windows of another private session remain ineligible drop targets.
pub fn drop_tabs_outside_with_private(
    b: &mut bay_state::Browser,
    tab_ids: &[String],
    source: &str,
    x: f64,
    y: f64,
) -> Option<String> {
    drop_tabs_outside_impl(b, tab_ids, source, x, y, true)
}
fn drop_tabs_outside_impl(
    b: &mut bay_state::Browser,
    tab_ids: &[String],
    source: &str,
    x: f64,
    y: f64,
    private_handoff: bool,
) -> Option<String> {
    use bay_state::number::JsNumber;
    let from = b.windows.get(source)?;
    let private = from.incognito;
    if (private && !private_handoff) || tab_ids.is_empty() {
        return None;
    }
    if private
        && tab_ids.iter().any(|id| {
            b.tabs
                .get(id)
                .is_none_or(|t| t.window_id != source || t.space_id != from.space_id)
        })
    {
        return None;
    }
    let frame = from.frame.map(|f| f.map(|v| v.0));
    // AppKit's screen points, from the bottom-left.
    let point = frame.map(|[fx, fy, _, height]| (fx + x, fy + height - y));
    let over = window_under_pointer(b, source, x, y).map(|(id, _, _)| id);
    if let Some(over) = over {
        b.move_tabs_to_window(tab_ids, Some(&over));
        return Some(over);
    }
    if !private
        && b.view_tab_ids(source, None)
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
            space_id: Some(space_id.clone()),
            incognito: private,
            private_context: private.then_some(space_id),
            tab_ids: tab_ids.to_vec(),
            frame,
            size: frame
                .is_none()
                .then_some([JsNumber(width), JsNumber(height)]),
            ..Default::default()
        }),
    )
}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    use bay_state::{Browser, number::JsNumber, store::CreateWindow};
    #[test]
    fn pointer_crosses_into_the_other_window_without_changing_screen_geometry() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let source = b.create_window(CreateWindow::default());
        let target = b.create_window(CreateWindow::default());
        b.windows.get_mut(&source).unwrap().frame = Some([0., 0., 800., 600.].map(JsNumber));
        b.windows.get_mut(&target).unwrap().frame = Some([800., 0., 800., 600.].map(JsNumber));
        b.ui.focus_order = vec![target.clone(), source.clone()];
        assert_eq!(
            window_under_pointer(&b, &source, 820., 21.),
            Some((target.clone(), 20., 21.))
        );
        assert_eq!(window_under_pointer(&b, &source, 500., 21.), None);
        b.windows.get_mut(&target).unwrap().incognito = true;
        assert_eq!(window_under_pointer(&b, &source, 820., 21.), None);
    }

    #[test]
    fn detached_window_keeps_store_state_and_plans_reopen() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let id = b.create_window(CreateWindow::default());
        let mut windows = Windows::default();
        assert!(
            windows
                .plan(&b)
                .iter()
                .any(|op| matches!(op, WindowOp::Open(spec) if spec.id == id))
        );
        assert!(windows.is_open(&id));
        windows.detached(&id);
        assert!(!windows.is_open(&id));
        assert!(b.windows.contains_key(&id));
        assert!(
            windows
                .plan(&b)
                .iter()
                .any(|op| matches!(op, WindowOp::Open(spec) if spec.id == id))
        );
    }
}
