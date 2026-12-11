//! Close-window and move-to-space questions (lib/windowClose.ts and lib/actions.ts).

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
    let count = |n: usize| format!("{n} {}", if n == 1 { "tab" } else { "tabs" });
    if counts.len() <= 1 {
        return format!(
            "This window has {} open in your {} space.",
            count(tabs.len()),
            name(&w.space_id)
        );
    }
    let mut message = "Closing this window closes all tabs open across spaces:".to_owned();
    for (space, n) in counts {
        message.push_str(&format!("\n  • {} in {}", count(n), name(space)));
    }
    message
}
