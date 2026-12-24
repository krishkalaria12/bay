//! Settings › Spaces' words about a space (SpaceDetailsPane).

use bay_state::Browser;

use super::plural;

/// What a space holds, as its details say: "3 pages in history · 1 bookmark".
pub fn stats(b: &Browser, space: &str) -> String {
    let pages = b.history_of(space).len();
    let bookmarks = b.bookmarks.roots.get(space).map_or(0, |r| {
        b.bookmarks.folder_links(&r.bar).len() + b.bookmarks.folder_links(&r.other).len()
    });
    format!(
        "{} in history · {}",
        plural(pages, "page"),
        plural(bookmarks, "bookmark")
    )
}
