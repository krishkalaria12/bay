//! Opening an address from one of the app's pages (components/bookmarks/actions.ts openUrl, openModeFor): in the
//! window's tab, a new tab in front or behind, beside it in Split View, or a new window, private or not.

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab, OpenPane};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Current,
    Foreground,
    Background,
    Split,
    Window,
    Incognito,
}

/// The mode a click with these modifiers asks for (openModeFor): ⌘ (or the middle button) a new tab, behind unless ⇧
/// is held too; ⌥ beside in Split View; ⇧ a new window; else this tab.
pub fn open_mode_for(command: bool, shift: bool, option: bool, middle: bool) -> OpenMode {
    if command || middle {
        if shift {
            OpenMode::Foreground
        } else {
            OpenMode::Background
        }
    } else if option {
        OpenMode::Split
    } else if shift {
        OpenMode::Window
    } else {
        OpenMode::Current
    }
}

/// Opens `url` from `window_id` (else the focused window) as `mode` asks (openUrl).
pub fn open_url(b: &mut Browser, url: &str, window_id: Option<&str>, mode: OpenMode) {
    let id = b.resolve_window_id(window_id);
    if mode == OpenMode::Incognito {
        b.create_window(CreateWindow {
            incognito: true,
            url: Some(url.to_owned()),
            ..Default::default()
        });
        return;
    }
    let Some(id) = id.clone().filter(|_| mode != OpenMode::Window) else {
        // From a private window, a new window stays private.
        let source = id.as_ref().and_then(|id| b.windows.get(id)).cloned();
        let created = b.create_window(CreateWindow {
            incognito: source.as_ref().is_some_and(|w| w.incognito),
            space_id: source.filter(|w| !w.incognito).map(|w| w.space_id),
            url: Some(url.to_owned()),
            ..Default::default()
        });
        b.set_focused_window(&created);
        return;
    };
    let tab = b.active_tab_id(&id, None);
    if mode == OpenMode::Split {
        let pane = OpenPane {
            url: Some(url.to_owned()),
            ..Default::default()
        };
        if b.open_split_pane(&id, pane).is_ok() {
            return;
        }
        b.new_tab(
            &id,
            NewTab {
                url: Some(url.to_owned()),
                ..Default::default()
            },
        );
        return;
    }
    if let (OpenMode::Current, Some(tab)) = (mode, &tab) {
        b.navigate(tab, url, true);
        return;
    }
    let background = mode == OpenMode::Background;
    b.new_tab(
        &id,
        NewTab {
            url: Some(url.to_owned()),
            background,
            opener_id: if background { tab } else { None },
            ..Default::default()
        },
    );
}
