//! Close-window and move-to-space questions (lib/windowClose.ts and lib/actions.ts).

use crate::desktop_text::{label, language, tabs as tab_count};
use bay_state::Browser;

/// The close question's message, grouped by the spaces whose tabs close.
pub fn closing_message(b: &Browser, window: &str, tabs: &[String]) -> String {
    let Some(w) = b.windows.get(window) else {
        return String::new();
    };
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for id in tabs {
        let space = b
            .tabs
            .get(id)
            .map_or(w.space_id.as_str(), |t| t.space_id.as_str());
        if let Some((_, count)) = counts.iter_mut().find(|(id, _)| *id == space) {
            *count += 1;
        } else {
            counts.push((space, 1));
        }
    }
    let name = |id: &str| b.spaces.get(id).map_or("Incognito", |s| s.name.as_str());
    let count = |n| tab_count(language(), n);
    if counts.len() <= 1 {
        return label("desktop.single")
            .replace("{tabs}", &count(tabs.len()))
            .replace("{space}", name(&w.space_id));
    }
    let mut message = label("desktop.multiple").to_owned();
    for (space, n) in counts {
        message.push_str("\n  • ");
        message.push_str(
            &label("desktop.inSpace")
                .replace("{tabs}", &count(n))
                .replace("{space}", name(space)),
        );
    }
    message
}
