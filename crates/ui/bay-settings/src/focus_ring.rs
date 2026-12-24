//! The outline a Settings control wears while the keyboard is on it: Bay's own, so every desktop draws it.

/// A keyboard stop that clicks on Return or Space and shows Bay's focus outline.
pub trait Focus: gpui::StatefulInteractiveElement {
    fn focus_ring(self, dark: bool) -> Self {
        self.focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(bay_widgets::controls::focus_ring(dark))
    }
}

impl<E: gpui::StatefulInteractiveElement> Focus for E {}

/// A switch's, checkbox's or radio button's state for accessibility.
pub fn toggled(on: bool) -> gpui::Toggled {
    if on {
        gpui::Toggled::True
    } else {
        gpui::Toggled::False
    }
}
