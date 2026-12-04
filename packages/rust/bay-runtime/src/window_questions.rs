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

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, resolve_typed};

    #[test]
    fn close_question_counts_each_space() {
        let mut b = Browser::new(resolve_typed);
        let w = b.create_window(CreateWindow::default());
        let first = b.windows[&w].space_id.clone();
        b.update_space(
            &first,
            bay_state::store::SpacePatch {
                name: Some("Work".into()),
                ..Default::default()
            },
        );
        b.new_tab(&w, NewTab::default());
        let tab = b.active_tab_id(&w, None).unwrap();
        let other = b.create_space("Personal", None, None, None, None);
        b.switch_space(&w, &other);
        b.new_tab(&w, NewTab::default());
        let second = b.active_tab_id(&w, None).unwrap();
        assert_eq!(
            closing_message(&b, &w, &[tab, second]),
            "Closing this window closes all tabs open across spaces:\n  • 1 tab in Work\n  • 1 tab in Personal"
        );
    }
}
