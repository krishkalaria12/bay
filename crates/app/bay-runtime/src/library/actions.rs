//! What the Library does to the store (components/library/actions.ts, pages/pageUrls.ts openInternalPage).

use std::path::{Path, PathBuf};

use bay_state::Browser;
use bay_state::model::internal_page_of;
use bay_state::store::{NewTab, TabPatch};

use super::doc::{easel_id_of, easel_url};

/// Filename shared by Library exports, captures and Easels. The host supplies the directory
/// and occupancy check so this remains independent of the filesystem.
pub fn available_path(dir: &Path, name: &str, ext: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let stem: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let stem = if stem.trim().is_empty() {
        "Image".to_owned()
    } else {
        stem
    };
    (1..)
        .map(|n| {
            if n == 1 {
                dir.join(format!("{stem}.{ext}"))
            } else {
                dir.join(format!("{stem} {n}.{ext}"))
            }
        })
        .find(|p| !taken(p))
        .unwrap_or_else(|| dir.join(format!("{stem}.{ext}")))
}

/// The Library as a page in the window, at a section (`bay://library?q=easels`): the tab already showing it (sent
/// to the section asked for), else the blank tab the window shows, else a new one.
pub fn open_library_page(b: &mut Browser, window_id: &str, section: Option<&str>) {
    let url = match section {
        Some(s) => format!("bay://library?q={s}"),
        None => "bay://library".to_owned(),
    };
    let existing = b.view_tab_ids(window_id, None).into_iter().find(|id| {
        b.tabs
            .get(id)
            .is_some_and(|t| internal_page_of(t.destination()) == Some("library"))
    });
    if let Some(id) = existing {
        if section.is_some() {
            b.navigate(&id, &url, false);
        }
        b.activate(&id, Some(window_id));
        return;
    }
    if let Some(active) = b
        .active_tab_id(window_id, None)
        .filter(|id| b.tabs.get(id).is_some_and(|t| t.url.is_empty()))
    {
        b.navigate(&active, &url, false);
        return;
    }
    b.new_tab(
        window_id,
        NewTab {
            url: Some(url),
            ..Default::default()
        },
    );
}

/// The tabs showing the Easel, anywhere.
pub fn easel_tabs(b: &Browser, easel_id: &str) -> Vec<String> {
    b.tabs
        .values()
        .filter(|t| easel_id_of(t.destination()).as_deref() == Some(easel_id))
        .map(|t| t.id.clone())
        .collect()
}

/// Opens the Easel (openEaselTab): the window's tab showing it, else a new pinned tab named for it.
pub fn open_easel_tab(
    b: &mut Browser,
    window_id: &str,
    easel_id: &str,
    title: &str,
) -> Option<String> {
    let existing = b.view_tab_ids(window_id, None).into_iter().find(|id| {
        b.tabs
            .get(id)
            .and_then(|t| easel_id_of(t.destination()))
            .as_deref()
            == Some(easel_id)
    });
    if let Some(id) = existing {
        b.activate(&id, Some(window_id));
        return Some(id);
    }
    let url = easel_url(easel_id);
    let id = b.new_tab(
        window_id,
        NewTab {
            url: Some(url.clone()),
            ..Default::default()
        },
    )?;
    b.update_tab(
        &id,
        TabPatch {
            custom_title: Some(Some(title.to_owned())),
            ..Default::default()
        },
        None,
    );
    b.pin_rows(std::slice::from_ref(&id), true);
    b.set_pinned_url(&id, Some(&url));
    Some(id)
}

/// A tab in the Library opened: its space shown, then the tab (Library rows' press).
pub fn show_tab(b: &mut Browser, window_id: &str, tab_id: &str) {
    let Some(space) = b.tabs.get(tab_id).map(|t| t.space_id.clone()) else {
        return;
    };
    b.switch_space(window_id, &space);
    b.activate(tab_id, Some(window_id));
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use bay_state::store::{Clock, CreateWindow};

    use super::*;

    #[test]
    fn exported_names_stay_in_the_directory_and_skip_taken_numbers() {
        let dir = Path::new("downloads");
        assert_eq!(
            available_path(dir, r"a/b\c:d", "png", |_| false),
            dir.join("a-b-c-d.png")
        );
        assert_eq!(
            available_path(dir, " ", "html", |p| p == dir.join("Image.html")
                || p == dir.join("Image 2.html")),
            dir.join("Image 3.html")
        );
    }

    fn browser() -> (Browser, String) {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow {
            url: Some("https://keep.example/".into()),
            ..Default::default()
        });
        (b, w)
    }

    fn shown(b: &Browser, w: &str) -> String {
        let id = b.active_tab_id(w, None).unwrap();
        b.tabs[&id].destination().to_owned()
    }

    #[test]
    fn the_library_page_reuses_its_tab_and_goes_to_the_section_asked() {
        let (mut b, w) = browser();
        let before = b.tabs.len();
        open_library_page(&mut b, &w, None);
        assert_eq!(b.tabs.len(), before + 1);
        assert_eq!(shown(&b, &w), "bay://library");
        open_library_page(&mut b, &w, Some("easels"));
        assert_eq!(b.tabs.len(), before + 1);
        assert_eq!(shown(&b, &w), "bay://library?q=easels");
    }

    #[test]
    fn a_blank_tab_becomes_the_library() {
        let (mut b, w) = browser();
        let blank = b.new_tab(&w, NewTab::default()).unwrap();
        let before = b.tabs.len();
        open_library_page(&mut b, &w, None);
        assert_eq!(b.tabs.len(), before);
        assert_eq!(b.tabs[&blank].destination(), "bay://library");
    }

    #[test]
    fn an_easel_opens_once_as_a_pinned_tab_named_for_it() {
        let (mut b, w) = browser();
        let id = open_easel_tab(&mut b, &w, "easel-1", "Ideas").unwrap();
        let t = &b.tabs[&id];
        assert_eq!(t.custom_title.as_deref(), Some("Ideas"));
        assert_eq!(t.pinned_row, Some(true));
        assert_eq!(t.pinned_url.as_deref(), Some("bay://easel/easel-1"));
        assert_eq!(
            open_easel_tab(&mut b, &w, "easel-1", "Ideas"),
            Some(id.clone())
        );
        assert_eq!(easel_tabs(&b, "easel-1"), [id]);
    }
}
