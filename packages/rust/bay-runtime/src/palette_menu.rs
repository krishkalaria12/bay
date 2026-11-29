//! A palette's own menu (commandBar/CommandBarActionMenu.tsx PaletteActionMenu): actions with an icon, a key hint and
//! a check, searched as typed, picked with the arrows; and the downloads palette's two (DownloadsPanel.tsx's ⌘K
//! downloadActions and ⌘P filters).

use bay_state::model::Download;

use crate::downloads::{FILTERS, Filter, is_finished};

/// One of the menu's actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaletteAction {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// The key that runs it from the palette, as a keycap ("⇧⌘C").
    pub hint: Option<String>,
    /// A line above it.
    pub separator: bool,
    pub checked: bool,
}

impl PaletteAction {
    pub fn new(id: &str, title: impl Into<String>, icon: &str) -> Self {
        Self {
            id: id.to_owned(),
            title: title.into(),
            icon: icon.to_owned(),
            ..Default::default()
        }
    }

    pub fn hint(mut self, hint: &str) -> Self {
        self.hint = Some(hint.to_owned());
        self
    }

    pub fn separator(mut self, separator: bool) -> Self {
        self.separator = separator;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

/// The actions whose title holds the search, in order.
pub fn matching<'a>(actions: &'a [PaletteAction], query: &str) -> Vec<&'a PaletteAction> {
    let query = query.trim().to_lowercase();
    actions
        .iter()
        .filter(|a| a.title.to_lowercase().contains(&query))
        .collect()
}

/// The row picked after a step of `delta`, round the ends.
pub fn step(selected: usize, count: usize, delta: isize) -> usize {
    if count == 0 {
        return 0;
    }
    let at = selected.min(count - 1) as isize;
    (at + delta).rem_euclid(count as isize) as usize
}

/// The action a key's hint names ("⌘↩", "⇧⌘C", "⇧⌫"), the last only with the search empty.
pub fn by_hint<'a>(
    actions: &'a [PaletteAction],
    hint: &str,
    query: &str,
) -> Option<&'a PaletteAction> {
    if hint == "⇧⌫" && !query.is_empty() {
        return None;
    }
    actions.iter().find(|a| a.hint.as_deref() == Some(hint))
}

/// ⌘P's kinds of file, the shown one checked.
pub fn filter_actions(current: Filter) -> Vec<PaletteAction> {
    FILTERS
        .iter()
        .enumerate()
        .map(|(i, (f, title, icon))| {
            PaletteAction::new(&i.to_string(), *title, icon).checked(*f == current)
        })
        .collect()
}

/// What ⌘K offers: for the selected download (`exists`: its file is there; `tidy`: Tidy Name's offer), then the
/// palette's own (`ask`: Ask Where to Save Each File, once known; `clearable`: a finished one to clear).
pub fn download_actions(
    d: Option<&Download>,
    exists: bool,
    when_done: bool,
    tidy: Option<&str>,
    ask: Option<bool>,
    clearable: bool,
) -> Vec<PaletteAction> {
    let mut actions = Vec::new();
    if let Some(d) = d {
        let copy = PaletteAction::new("copy", "Copy Download Link", "link").hint("⇧⌘C");
        if d.state == "downloading" {
            actions.push(if d.paused == Some(true) {
                PaletteAction::new("resume", "Resume", "play").hint("↩")
            } else {
                PaletteAction::new("pause", "Pause", "pause").hint("↩")
            });
            actions.push(
                PaletteAction::new("whenDone", "Open When Done", "arrow.up.forward.app")
                    .checked(when_done),
            );
            actions.push(PaletteAction::new(
                "cancel",
                "Cancel Download",
                "xmark.circle",
            ));
            actions.push(copy);
        } else {
            if let Some(name) = tidy.filter(|_| is_finished(d)) {
                actions.push(
                    PaletteAction::new("tidy", format!("Rename to “{name}”"), "wand.and.stars")
                        .hint("⌘K"),
                );
            }
            if exists {
                actions.push(PaletteAction::new("open", "Open", "arrow.up.forward.app").hint("↩"));
                actions.push(PaletteAction::new("reveal", "Show in Finder", "finder").hint("⌘↩"));
                actions.push(PaletteAction::new("copyFile", "Copy File", "doc.on.doc"));
            }
            if is_finished(d) && !d.path.is_empty() {
                actions.push(PaletteAction::new(
                    "copyPath",
                    "Copy Path",
                    "text.alignleft",
                ));
            }
            actions.push(copy);
            if exists {
                actions.push(PaletteAction::new("trash", "Move to Trash", "trash").separator(true));
            }
            actions.push(
                PaletteAction::new("remove", "Remove from List", "minus.circle")
                    .hint(if exists { "⇧⌫" } else { "↩" })
                    .separator(!exists),
            );
        }
    }
    let mut folder =
        PaletteAction::new("folder", "Open Downloads Folder", "folder").separator(d.is_some());
    if d.is_none() {
        folder = folder.hint("↩");
    }
    actions.push(folder);
    if let Some(ask) = ask {
        actions.push(
            PaletteAction::new(
                "ask",
                "Ask Where to Save Each File",
                "folder.badge.questionmark",
            )
            .checked(ask),
        );
    }
    if clearable {
        actions.push(PaletteAction::new("clear", "Clear Downloads", "clear"));
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(state: &str) -> Download {
        serde_json::from_value(serde_json::json!({
            "id": "1", "url": "https://x.example/a.zip", "filename": "a.zip", "path": "/d/a.zip", "state": state,
        }))
        .unwrap()
    }

    fn ids(actions: &[PaletteAction]) -> Vec<&str> {
        actions.iter().map(|a| a.id.as_str()).collect()
    }

    #[test]
    fn a_finished_download_offers_its_file_then_the_palette() {
        let d = download("complete");
        let actions = download_actions(Some(&d), true, false, Some("A.zip"), Some(true), true);
        assert_eq!(
            ids(&actions),
            [
                "tidy", "open", "reveal", "copyFile", "copyPath", "copy", "trash", "remove",
                "folder", "ask", "clear"
            ]
        );
        assert_eq!(actions[0].title, "Rename to “A.zip”");
        assert!(actions[6].separator && actions[8].separator);
        assert!(actions[9].checked);
        assert_eq!(
            by_hint(&actions, "⇧⌫", "").map(|a| a.id.as_str()),
            Some("remove")
        );
        assert_eq!(by_hint(&actions, "⇧⌫", "x"), None);
        assert_eq!(
            by_hint(&actions, "⌘↩", "").map(|a| a.id.as_str()),
            Some("reveal")
        );
    }

    #[test]
    fn a_running_download_offers_pause_and_nothing_selected_offers_the_folder() {
        let d = download("downloading");
        let actions = download_actions(Some(&d), false, true, None, None, false);
        assert_eq!(
            ids(&actions),
            ["pause", "whenDone", "cancel", "copy", "folder"]
        );
        assert!(actions[1].checked);
        let none = download_actions(None, false, false, None, None, false);
        assert_eq!(ids(&none), ["folder"]);
        assert_eq!(none[0].hint.as_deref(), Some("↩"));
        assert!(!none[0].separator);
    }

    #[test]
    fn search_and_steps() {
        let actions = filter_actions(Filter::All);
        assert!(actions[0].checked);
        assert_eq!(matching(&actions, "").len(), actions.len());
        assert!(matching(&actions, "zzz").is_empty());
        assert_eq!(step(0, 3, -1), 2);
        assert_eq!(step(2, 3, 1), 0);
        assert_eq!(step(5, 3, 1), 0);
        assert_eq!(step(0, 0, 1), 0);
    }
}
