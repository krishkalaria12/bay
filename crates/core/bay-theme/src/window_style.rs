//! What the mods that are on ask of whole windows: a font, an accent color and the window's own colors. The plugin
//! service works it out and leaves it here, where every window's theme key is made, so a window's chrome, its panels
//! and its popovers can't disagree. Incognito windows never read it.

use std::cell::RefCell;
use std::rc::Rc;

use bay_state::Browser;
use bay_state::model::SpaceTheme;

use crate::look::{DEFAULT_GRAIN, DEFAULT_INTENSITY};

/// Colors are "#RRGGBB". The default is Bay's own look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowStyle {
    /// `rounded`, `serif`, `mono` or a family that may not be installed.
    pub font: Option<String>,
    /// On, chosen or focused. Mixed with the text's color where it wouldn't show.
    pub accent: Option<String>,
    /// One to three, instead of the space's.
    pub colors: Vec<String>,
    /// How strongly `colors` fill the window, 0–100.
    pub intensity: Option<u8>,
}

impl WindowStyle {
    /// Its colors as a space's own theme has them.
    pub(crate) fn theme(&self) -> Option<SpaceTheme> {
        (!self.colors.is_empty()).then(|| SpaceTheme {
            colors: self.colors.clone(),
            intensity: self
                .intensity
                .map_or(DEFAULT_INTENSITY, |percent| f64::from(percent) / 100.)
                .into(),
            grain: DEFAULT_GRAIN.into(),
            extra: Default::default(),
        })
    }
}

#[derive(Default)]
struct Styles {
    all: Rc<WindowStyle>,
    /// A mod being tried in one window, by its id.
    preview: Option<(String, Rc<WindowStyle>)>,
}

thread_local! { static STYLES: RefCell<Styles> = RefCell::default(); }

/// Every window's style from the next frame on, and the one window's that previews another.
pub fn set_window_styles(all: WindowStyle, preview: Option<(String, WindowStyle)>) {
    STYLES.set(Styles {
        all: Rc::new(all),
        preview: preview.map(|(window, style)| (window, Rc::new(style))),
    });
}

/// The window's style, or the one of the window in front for an app window such as Settings.
pub fn window_style(b: &Browser, window_id: Option<&str>) -> Rc<WindowStyle> {
    let id = crate::shown_window(b, window_id);
    if b.windows.get(id).is_some_and(|w| w.incognito) {
        return Rc::default();
    }
    STYLES.with_borrow(|styles| match &styles.preview {
        Some((window, style)) if window == id => style.clone(),
        _ => styles.all.clone(),
    })
}

/// The fonts a window asks for, first wish first: a mod's, then the one chosen in Settings.
pub fn window_fonts(b: &Browser, window_id: Option<&str>) -> Vec<String> {
    let chosen = b.settings.str("interfaceFont").filter(|f| !f.is_empty());
    window_style(b, window_id)
        .font
        .iter()
        .cloned()
        .chain(chosen.map(str::to_owned))
        .collect()
}
