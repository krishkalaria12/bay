//! Import Images…: the chosen files copied one at a time, then added to the Library in one change.

use super::doc::{LibraryMedia, file_name_of};

/// A chosen image's copy in the Library's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageCopy {
    pub name: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// Copies each file in turn with `copy` (the copy's path and size), leaving out those it can't read.
pub fn copy_images(
    files: &[String],
    copy: impl Fn(&str) -> Option<(String, u32, u32)>,
) -> Vec<ImageCopy> {
    files
        .iter()
        .filter_map(|file| {
            let (path, width, height) = copy(file)?;
            let name = Some(file_name_of(file)).filter(|n| !n.is_empty());
            Some(ImageCopy {
                name: name.unwrap_or("Image").to_owned(),
                path,
                width,
                height,
            })
        })
        .collect()
}

/// The copies as the Library lists them. They share a time, so they stay in the order they were chosen.
pub fn media_of(
    copies: Vec<ImageCopy>,
    mut new_id: impl FnMut() -> String,
    now: f64,
) -> Vec<LibraryMedia> {
    copies
        .into_iter()
        .map(|copy| LibraryMedia {
            id: new_id(),
            name: copy.name,
            path: copy.path,
            width: f64::from(copy.width).into(),
            height: f64::from(copy.height).into(),
            created_at: now.into(),
            source: None,
        })
        .collect()
}

/// Adds the media with one call of `add`; when that fails, their files go again. How many were added.
pub fn add_or_discard(
    media: Vec<LibraryMedia>,
    add: impl FnOnce(Vec<LibraryMedia>) -> bool,
) -> usize {
    if media.is_empty() {
        return 0;
    }
    let paths: Vec<String> = media.iter().map(|m| m.path.clone()).collect();
    if add(media) {
        return paths.len();
    }
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
    0
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::Path;

    use bay_state::DataDir;

    use super::*;
    use crate::library::doc::LIBRARY;
    use crate::library::kept::{Change, Kept};
    use crate::library::{LibraryData, lists::media_shown};

    /// Copies "c.png", "a.png" and "b.png" and adds them; "broken.png" can't be read. How many were added, and how
    /// many times the Library was asked to change.
    fn import(root: &Path, library: &mut Kept<LibraryData>) -> (usize, u32) {
        let folder = root.join("Library Media");
        std::fs::create_dir_all(&folder).unwrap();
        let files = ["/x/c.png", "/x/broken.png", "/x/a.png", "/x/b.png"].map(str::to_owned);
        let copies = copy_images(&files, |file| {
            let name = file_name_of(file);
            if name == "broken.png" {
                return None;
            }
            let copy = folder.join(name);
            std::fs::write(&copy, "image").unwrap();
            Some((copy.to_string_lossy().into_owned(), 4, 3))
        });
        let mut ids = 0;
        let media = media_of(
            copies,
            || {
                ids += 1;
                format!("media-{ids}")
            },
            5.,
        );
        let changes = Cell::new(0);
        let added = add_or_discard(media, |media| {
            changes.set(changes.get() + 1);
            library.change(Some(&DataDir::new(root)), |d| {
                media.into_iter().for_each(|m| d.add_media(m));
                true
            }) == Change::Saved
        });
        (added, changes.get())
    }

    #[test]
    fn images_are_added_in_one_change_in_the_order_they_were_chosen() {
        let scratch = tempfile::tempdir().unwrap();
        let mut library = Kept::new(LibraryData::default());
        assert_eq!(import(scratch.path(), &mut library), (3, 1));
        let read = LibraryData::load(&DataDir::new(scratch.path())).unwrap();
        for data in [&*library, &read] {
            let names: Vec<_> = media_shown(data, "").iter().map(|m| &m.name).collect();
            assert_eq!(names, ["c.png", "a.png", "b.png"]);
        }
    }

    #[test]
    fn a_library_that_cant_be_saved_keeps_no_copies() {
        let scratch = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(scratch.path().join(LIBRARY).join("inside")).unwrap();
        let mut library = Kept::new(LibraryData::default());
        assert_eq!(import(scratch.path(), &mut library), (0, 1));
        assert!(library.media.is_empty());
        let copies = std::fs::read_dir(scratch.path().join("Library Media")).unwrap();
        assert_eq!(copies.count(), 0);
    }
}
