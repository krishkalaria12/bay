//! The font a window's text is in: the system's unless a mod or the choice in Settings names another. A font that isn't
//! on this computer is passed over, so text never falls to whatever the system would put in its place.

use std::cell::OnceCell;
use std::collections::BTreeSet;

use gpui::{App, SharedString, Window};

thread_local! {
    /// The installed families. Listing them takes a while, so it's done once, and only for a font called by its name.
    static INSTALLED: OnceCell<BTreeSet<String>> = const { OnceCell::new() };
}

fn with_installed<R>(cx: &App, read: impl FnOnce(&BTreeSet<String>) -> R) -> R {
    INSTALLED.with(|cell| {
        read(cell.get_or_init(|| cx.text_system().all_font_names().into_iter().collect()))
    })
}

/// The installed families by name, without the system's private ones.
pub fn installed(cx: &App) -> Vec<String> {
    with_installed(cx, |all| {
        let mut names: Vec<String> = all
            .iter()
            .filter(|f| !f.starts_with('.'))
            .cloned()
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names
    })
}

/// The families that stand for `rounded`, `serif` and `mono`, best first. Only a Mac has all three as faces of the
/// system's own font.
fn system_faces(word: &str) -> Option<&'static [&'static str]> {
    let mac = cfg!(target_os = "macos");
    let windows = cfg!(target_os = "windows");
    Some(match word {
        "rounded" if mac => &[".AppleSystemUIFontRounded"],
        "serif" if mac => &[".AppleSystemUIFontSerif"],
        "mono" if mac => &[".AppleSystemUIFontMonospaced"],
        "serif" if windows => &["Georgia"],
        "mono" if windows => &["Cascadia Mono", "Consolas"],
        "rounded" => &["Nunito", "Quicksand", "Varela Round"],
        "serif" => &["Noto Serif", "DejaVu Serif", "Liberation Serif"],
        "mono" => &["Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono"],
        _ => return None,
    })
}

/// The family `font` stands for here: `rounded`, `serif`, `mono` or a name. None when it isn't installed.
pub fn family(font: &str, cx: &App) -> Option<SharedString> {
    let faces = system_faces(font);
    faces
        .unwrap_or(&[font])
        .iter()
        // The system's private faces are always there, and never listed.
        .find(|face| {
            (faces.is_some() && face.starts_with('.'))
                || with_installed(cx, |all| all.contains(**face))
        })
        .map(|face| SharedString::from((*face).to_owned()))
}

/// Gives the window's text the first of `wishes` that's installed, else the system's font. A window calls this as it
/// draws, before anything measures text.
pub fn follow(wishes: &[String], window: &mut Window, cx: &App) {
    window.set_font_family(wishes.iter().find_map(|font| family(font, cx)));
}
