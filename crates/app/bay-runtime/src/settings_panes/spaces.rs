//! Settings › Spaces' words about a space (SpaceDetailsPane).

use bay_state::Browser;

/// What a space holds, as its details say: "3 pages in history · 1 bookmark".
pub fn stats(b: &Browser, space: &str) -> String {
    let pages = b.history.get(space).map_or(0, Vec::len);
    let bookmarks = b.bookmarks.roots.get(space).map_or(0, |r| {
        b.bookmarks.folder_links(&r.bar).len() + b.bookmarks.folder_links(&r.other).len()
    });
    format!(
        "{} in history · {}",
        plural(pages, "page"),
        plural(bookmarks, "bookmark")
    )
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::resolve_typed;

    #[test]
    fn counts_an_empty_space() {
        let b = Browser::new(resolve_typed);
        assert_eq!(stats(&b, "nowhere"), "0 pages in history · 0 bookmarks");
        assert_eq!(plural(1, "page"), "1 page");
    }
}
