//! The New Tab page's extras (components/newTab/NewTabExtras.tsx, PersonalizePanel.tsx, onboarding/personalize.tsx):
//! the Personalize button, the look it picks for the window's space and the tab layout it picks for the window.

use bay_state::Browser;
use bay_state::store::SpacePatch;

/// Bay's own look's colours (store/spaces.ts BAY_THEME, the first space's), which lead the colour choices.
pub const BAY_THEME_COLORS: [&str; 3] = ["#3A6073", "#733A43", "#736A3A"];

/// Personalize shows in regular windows, not private ones.
pub fn shows_personalize(b: &Browser, window_id: &str) -> bool {
    b.windows.get(window_id).is_some_and(|w| !w.incognito)
}

/// What the colour picker has chosen for the window's space (ThemeColorPicker): Bay's look, a preset colour, or
/// neither (another theme).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookChoice {
    Bay,
    Color(String),
    Other,
}

pub fn look_choice(b: &Browser, window_id: &str) -> Option<LookChoice> {
    let w = b.windows.get(window_id).filter(|w| !w.incognito)?;
    let space = b.spaces.get(&w.space_id)?;
    Some(match space.theme.as_ref().and_then(Option::as_ref) {
        Some(theme) if theme.colors.iter().map(String::as_str).eq(BAY_THEME_COLORS) => {
            LookChoice::Bay
        }
        Some(_) => LookChoice::Other,
        None => LookChoice::Color(space.color.clone()),
    })
}

/// Gives the window's space the look picked: Bay's (purple under its theme) or a plain preset colour.
pub fn pick_look(b: &mut Browser, window_id: &str, choice: &LookChoice) {
    let Some(space) = b
        .windows
        .get(window_id)
        .filter(|w| !w.incognito)
        .map(|w| w.space_id.clone())
    else {
        return;
    };
    let patch = match choice {
        LookChoice::Bay => SpacePatch {
            color: Some("purple".into()),
            theme: Some(bay_state::store::default_space().theme.flatten()),
            ..Default::default()
        },
        LookChoice::Color(color) => SpacePatch {
            color: Some(color.clone()),
            theme: Some(None),
            ..Default::default()
        },
        LookChoice::Other => return,
    };
    b.update_space(&space, patch);
}

/// The window's tab layout, "sidebar" or "top".
pub fn tab_layout(b: &Browser, window_id: &str) -> String {
    b.windows
        .get(window_id)
        .and_then(|w| w.tab_layout.as_deref())
        .or(b.settings.str("tabLayout"))
        .unwrap_or("sidebar")
        .to_owned()
}

/// TabLayoutPicker: switches the window's layout when another is picked.
pub fn pick_tab_layout(b: &mut Browser, window_id: &str, layout: &str) {
    if tab_layout(b, window_id) != layout {
        b.toggle_tab_layout(window_id);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use bay_state::store::{Clock, CreateWindow};

    use super::*;

    fn browser() -> (Browser, String) {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow::default());
        (b, w)
    }

    #[test]
    fn picks_bay_or_a_plain_colour_for_the_windows_space() {
        let (mut b, w) = browser();
        pick_look(&mut b, &w, &LookChoice::Color("green".into()));
        assert_eq!(look_choice(&b, &w), Some(LookChoice::Color("green".into())));
        pick_look(&mut b, &w, &LookChoice::Bay);
        assert_eq!(look_choice(&b, &w), Some(LookChoice::Bay));
        let space = b.windows[&w].space_id.clone();
        assert_eq!(b.spaces[&space].color, "purple");
    }

    #[test]
    fn private_windows_have_no_personalize() {
        let (mut b, w) = browser();
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert!(shows_personalize(&b, &w));
        assert!(!shows_personalize(&b, &private));
        assert_eq!(look_choice(&b, &private), None);
    }

    #[test]
    fn the_layout_switches_only_when_another_is_picked() {
        let (mut b, w) = browser();
        let first = tab_layout(&b, &w);
        pick_tab_layout(&mut b, &w, &first);
        assert_eq!(tab_layout(&b, &w), first);
        let other = if first == "top" { "sidebar" } else { "top" };
        pick_tab_layout(&mut b, &w, other);
        assert_eq!(tab_layout(&b, &w), other);
    }
}
