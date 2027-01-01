//! The bookmarks bar (bookmarks/BookmarksBar.tsx): when it shows over a tab, what ⇧⌘B makes of the setting, and the
//! folder menus it opens.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;
use bay_state::store::{BookmarkNode, Bookmarks, is_incognito_space};
use serde_json::json;

use crate::bookmarks_page::bookmark_space_id;

/// The setting's modes (settings.bookmarksBar).
pub const MODES: [&str; 3] = ["always", "newTab", "never"];

/// Horizontal padding on each edge of the bookmarks bar (`space::SMALL` = 8 pt).
pub const BAR_EDGE_PADDING: f32 = 8.;
/// Strict lower bound on any rendered bookmark button's width:
/// left/right padding (`2 * space::LABEL` = 12 pt) + icon (`14` pt) = 26 pt
/// (actual minimum with flex gap is 32 pt).
pub const ITEM_MIN_WIDTH: f32 = 26.;

/// Inputs that determine how many bookmarks fit on one pane's bookmarks bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FitKey {
    pub bar_id: String,
    pub bookmarks_rev: u64,
    pub has_other: bool,
    pub pane_width_bits: u32,
    pub font: Option<String>,
}

impl FitKey {
    pub fn new(
        bar_id: &str,
        bookmarks_rev: u64,
        has_other: bool,
        pane_width: f32,
        font: Option<&str>,
    ) -> Self {
        Self {
            bar_id: bar_id.to_owned(),
            bookmarks_rev,
            has_other,
            pane_width_bits: pane_width.to_bits(),
            font: font.map(str::to_owned),
        }
    }

    pub fn matches(
        &self,
        bar_id: &str,
        bookmarks_rev: u64,
        has_other: bool,
        pane_width: f32,
        font: Option<&str>,
    ) -> bool {
        self.bookmarks_rev == bookmarks_rev
            && self.has_other == has_other
            && self.pane_width_bits == pane_width.to_bits()
            && self.bar_id == bar_id
            && self.font.as_deref() == font
    }

    pub fn same_content_and_chrome(
        &self,
        bar_id: &str,
        bookmarks_rev: u64,
        has_other: bool,
        font: Option<&str>,
    ) -> bool {
        self.bookmarks_rev == bookmarks_rev
            && self.has_other == has_other
            && self.bar_id == bar_id
            && self.font.as_deref() == font
    }

    pub fn pane_width(&self) -> f32 {
        f32::from_bits(self.pane_width_bits)
    }
}

/// Cached overflow measurement for one pane's bookmarks bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarFit {
    pub key: FitKey,
    /// First bookmark index that overflows the row, or `None` when all items fit.
    pub first_hidden: Option<usize>,
    /// True once prepaint confirmed `first_hidden` for `key` with the current `»` visibility.
    pub settled: bool,
    /// Defensive probe limit if items were ever narrower than `ITEM_MIN_WIDTH`.
    pub probe_limit: Option<usize>,
}

/// Bounded build plan for a single render of a pane's bookmarks bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarPlan {
    /// Maximum number of bookmark nodes to fetch, clone, and build this frame.
    pub build_limit: usize,
    /// First index hidden into `»` (rendered `.invisible()` if built during measurement).
    pub first_hidden: Option<usize>,
    /// True when steady-state for the current `FitKey` (only visible items are built).
    pub settled: bool,
    /// True when `build_limit` was an upper-bound probe rather than capped by `first_hidden`.
    pub probed_full: bool,
}

/// Result of reconciling prepainted bookmark bounds against the `BarPlan` used to render them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FitUpdate {
    pub next: BarFit,
    /// True when visible items or `»` visibility changed and GPUI must re-render.
    pub notify: bool,
}

/// Strict upper bound on how many bookmark items can possibly fit in `pane_width`,
/// plus a 2-item overflow margin for detection.
pub fn max_candidates(pane_width: f32) -> usize {
    let avail = (pane_width - BAR_EDGE_PADDING * 2.).max(0.);
    (avail / ITEM_MIN_WIDTH).ceil() as usize + 2
}

/// Plans the bounded prefix of bookmarks to build for a pane without allocating on cache hits.
pub fn plan_bar(
    state: Option<&BarFit>,
    bar_id: &str,
    bookmarks_rev: u64,
    has_other: bool,
    pane_width: f32,
    font: Option<&str>,
) -> BarPlan {
    let upper = max_candidates(pane_width);
    let Some(s) = state else {
        return BarPlan {
            build_limit: upper,
            first_hidden: None,
            settled: false,
            probed_full: true,
        };
    };
    if s.key
        .matches(bar_id, bookmarks_rev, has_other, pane_width, font)
    {
        if s.settled {
            return match s.first_hidden {
                Some(n) => BarPlan {
                    build_limit: n,
                    first_hidden: Some(n),
                    settled: true,
                    probed_full: false,
                },
                None => BarPlan {
                    build_limit: s.probe_limit.unwrap_or(upper),
                    first_hidden: None,
                    settled: true,
                    probed_full: true,
                },
            };
        }
        if let Some(limit) = s.probe_limit {
            return BarPlan {
                build_limit: limit,
                first_hidden: s.first_hidden,
                settled: false,
                probed_full: true,
            };
        }
        return match s.first_hidden {
            Some(n) => BarPlan {
                build_limit: n,
                first_hidden: Some(n),
                settled: false,
                probed_full: false,
            },
            None => BarPlan {
                build_limit: upper,
                first_hidden: None,
                settled: false,
                probed_full: true,
            },
        };
    }
    // Pure shrink with `»` already visible: no more than `n` items can fit.
    if s.key
        .same_content_and_chrome(bar_id, bookmarks_rev, has_other, font)
        && pane_width < s.key.pane_width()
        && let Some(n) = s.first_hidden
    {
        let capped = n.min(upper);
        return BarPlan {
            build_limit: capped,
            first_hidden: Some(capped),
            settled: false,
            probed_full: upper <= n,
        };
    }
    // Width grew, bookmarks changed, `has_other` changed, font changed, or space switched.
    let keep_hidden = (s.key.bar_id == bar_id).then_some(s.first_hidden).flatten();
    BarPlan {
        build_limit: upper,
        first_hidden: keep_hidden,
        settled: false,
        probed_full: true,
    }
}

/// Reconciles prepainted overflow measurement against `plan`.
/// Returns `None` on steady-state frames when nothing changed so callers skip `cx.defer`.
pub fn reconcile_fit(
    plan: BarPlan,
    key: impl FnOnce() -> FitKey,
    built_count: usize,
    has_more_beyond_built: bool,
    measured_overflow: Option<usize>,
) -> Option<FitUpdate> {
    if plan.settled && measured_overflow.is_none() {
        return None;
    }
    let was_more_shown = plan
        .first_hidden
        .is_some_and(|i| i < built_count || has_more_beyond_built);
    if let Some(k) = measured_overflow {
        let next_first = Some(k);
        // If `»` was already shown on this render, `row` already accounted for its width.
        let settled = was_more_shown;
        let notify = next_first != plan.first_hidden || !settled;
        return Some(FitUpdate {
            next: BarFit {
                key: key(),
                first_hidden: next_first,
                settled,
                probe_limit: None,
            },
            notify,
        });
    }
    if !has_more_beyond_built {
        // Every bookmark in the bar was built and fit; hiding `»` can only widen the row.
        return Some(FitUpdate {
            next: BarFit {
                key: key(),
                first_hidden: None,
                settled: true,
                probe_limit: None,
            },
            notify: plan.first_hidden.is_some(),
        });
    }
    if !plan.probed_full {
        // All `built_count` items in a capped prefix fit while more bookmarks remain beyond it.
        let next_first = Some(built_count);
        let notify = next_first != plan.first_hidden;
        return Some(FitUpdate {
            next: BarFit {
                key: key(),
                first_hidden: next_first,
                settled: true,
                probe_limit: None,
            },
            notify,
        });
    }
    // Defensive fallback: if items were ever narrower than `ITEM_MIN_WIDTH`, expand the probe.
    let next_limit = built_count.saturating_mul(2).max(built_count + 16);
    Some(FitUpdate {
        next: BarFit {
            key: key(),
            first_hidden: plan.first_hidden,
            settled: false,
            probe_limit: Some(next_limit),
        },
        notify: true,
    })
}

/// Returns up to `limit` existing child nodes of `folder_id`, plus whether any additional
/// existing child exists beyond `limit`.
pub fn folder_children_prefix<'a>(
    bookmarks: &'a Bookmarks,
    folder_id: &str,
    limit: usize,
) -> (Vec<&'a BookmarkNode>, bool) {
    let Some(folder) = bookmarks.nodes.get(folder_id) else {
        return (Vec::new(), false);
    };
    let mut iter = folder
        .children()
        .iter()
        .filter_map(|id| bookmarks.nodes.get(id));
    let mut out = Vec::with_capacity(limit.min(folder.children().len()));
    for _ in 0..limit {
        match iter.next() {
            Some(node) => out.push(node),
            None => return (out, false),
        }
    }
    (out, iter.next().is_some())
}

/// Whether `folder_id` contains at least one existing child node without allocating.
pub fn folder_has_children(bookmarks: &Bookmarks, folder_id: &str) -> bool {
    bookmarks.nodes.get(folder_id).is_some_and(|folder| {
        folder
            .children()
            .iter()
            .any(|id| bookmarks.nodes.contains_key(id))
    })
}

/// Returns the IDs of existing children of `folder_id` starting at `skip` (for lazy `»` menu).
pub fn overflow_child_ids(bookmarks: &Bookmarks, folder_id: &str, skip: usize) -> Vec<String> {
    bookmarks
        .nodes
        .get(folder_id)
        .map(|folder| {
            folder
                .children()
                .iter()
                .filter(|id| bookmarks.nodes.contains_key(*id))
                .skip(skip)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Syncs a button focus map against `shown` in O(K) time and returns `(active_stop_index, id -> index)`.
pub fn sync_stop_map<V>(
    buttons: &mut HashMap<String, V>,
    active_stop: Option<&str>,
    shown: &[String],
    mut make: impl FnMut() -> V,
) -> (usize, HashMap<String, usize>) {
    let shown_set: HashSet<&str> = shown.iter().map(String::as_str).collect();
    buttons.retain(|id, _| shown_set.contains(id.as_str()));
    let mut index = HashMap::with_capacity(shown.len());
    let mut stop = 0;
    for (at, id) in shown.iter().enumerate() {
        if active_stop == Some(id.as_str()) {
            stop = at;
        }
        buttons.entry(id.clone()).or_insert_with(&mut make);
        index.insert(id.clone(), at);
    }
    (stop, index)
}

/// Whether the bar shows over the tab (useBookmarksBarShown): always, or on a blank tab for "newTab", never in a
/// private space.
pub fn shown(b: &Browser, tab_id: &str) -> bool {
    let Some(tab) = b.tabs.get(tab_id) else {
        return false;
    };
    if is_incognito_space(&tab.space_id) {
        return false;
    }
    match b.settings.str("bookmarksBar").unwrap_or("never") {
        "always" => true,
        "newTab" => tab.url.is_empty(),
        _ => false,
    }
}

/// Sets the bar's mode; anything but the three modes is ignored.
pub fn set_mode(b: &mut Browser, mode: &str) {
    if MODES.contains(&mode) {
        b.update_settings([("bookmarksBar".to_owned(), json!(mode))]);
    }
}

/// ⇧⌘B (toggleBookmarksBar): hides the bar when the window's tab shows it, else shows it always.
pub fn toggle(b: &mut Browser, window_id: &str) {
    let showing = b
        .active_tab_id(window_id, None)
        .is_some_and(|tab| shown(b, &tab));
    set_mode(b, if showing { "never" } else { "always" });
}

/// The bar's folder and the space's other bookmarks, for the window's space.
pub struct BarRoots {
    pub space_id: String,
    pub bar: Option<String>,
    pub other: Option<String>,
}

pub fn roots(b: &Browser, window_id: &str) -> BarRoots {
    let space_id = bookmark_space_id(b, window_id);
    let roots = b.bookmarks.roots.get(&space_id);
    BarRoots {
        bar: roots.map(|r| r.bar.clone()),
        other: roots.map(|r| r.other.clone()),
        space_id,
    }
}

/// A folder's menu entry, as its items' ids say what they do: `open:<id>`, `openAll:<folder>`,
/// `openAllWindow:<folder>` and `openAllIncognito:<folder>`.
#[derive(Clone, Debug, PartialEq)]
pub enum FolderEntry {
    Link {
        id: String,
        title: String,
    },
    Folder {
        id: String,
        title: String,
        children: Vec<FolderEntry>,
    },
    Empty,
    Separator,
    Action {
        id: String,
        title: String,
    },
}

const MENU_DEPTH: usize = 8;

/// The entries for `ids` (openFolderMenu's build): their links and folders, then a folder's Open All choices.
pub fn folder_entries(b: &Bookmarks, ids: &[String], parent: Option<&str>) -> Vec<FolderEntry> {
    entries(b, ids, parent, 0)
}

fn entries(b: &Bookmarks, ids: &[String], parent: Option<&str>, depth: usize) -> Vec<FolderEntry> {
    let mut out: Vec<FolderEntry> = ids
        .iter()
        .filter_map(|id| b.nodes.get(id))
        .map(|node| match node {
            BookmarkNode::Url { id, title, url, .. } => FolderEntry::Link {
                id: id.clone(),
                title: if title.is_empty() { url } else { title }.clone(),
            },
            BookmarkNode::Folder {
                id,
                title,
                children,
                ..
            } => FolderEntry::Folder {
                id: id.clone(),
                title: title.clone(),
                children: if depth < MENU_DEPTH {
                    entries(b, children, Some(id), depth + 1)
                } else {
                    Vec::new()
                },
            },
        })
        .collect();
    if out.is_empty() {
        out.push(FolderEntry::Empty);
    }
    let links = parent.map_or(0, |p| b.folder_links(p).len());
    if let (Some(parent), true) = (parent, links > 0) {
        out.extend([
            FolderEntry::Separator,
            FolderEntry::Action {
                id: format!("openAll:{parent}"),
                title: format!("Open All ({links})"),
            },
            FolderEntry::Action {
                id: format!("openAllWindow:{parent}"),
                title: "Open All in New Window".to_owned(),
            },
            FolderEntry::Action {
                id: format!("openAllIncognito:{parent}"),
                title: "Open All in Incognito Window".to_owned(),
            },
        ]);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, resolve_typed};

    /// A window whose active tab, the last one returned, shows `url`.
    pub(crate) fn browser(url: &str) -> (Browser, String, String) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow::default());
        let tab = b.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        );
        assert_eq!(b.active_tab_id(&w, None), tab);
        (b, w, tab.expect("a tab"))
    }

    #[test]
    fn shows_by_mode_and_toggles() {
        let (mut b, w, tab) = browser("");
        assert!(!shown(&b, &tab));
        set_mode(&mut b, "newTab");
        assert!(shown(&b, &tab));
        toggle(&mut b, &w);
        assert_eq!(b.settings.str("bookmarksBar"), Some("never"));
        toggle(&mut b, &w);
        assert_eq!(b.settings.str("bookmarksBar"), Some("always"));
        set_mode(&mut b, "sometimes");
        assert_eq!(b.settings.str("bookmarksBar"), Some("always"));

        let (mut b, _, tab) = browser("https://example.com/");
        set_mode(&mut b, "newTab");
        assert!(!shown(&b, &tab));
    }

    #[test]
    fn folder_entries_offer_open_all_only_with_links() {
        let (mut b, w, _) = browser("");
        let space = bookmark_space_id(&b, &w);
        let folder = b.add_bookmark_folder(&space, "Reading", None, None);
        assert_eq!(
            roots(&b, &w).bar.as_deref(),
            b.bookmarks.nodes[&folder].parent_id()
        );
        assert_eq!(
            folder_entries(&b.bookmarks, std::slice::from_ref(&folder), None),
            [FolderEntry::Folder {
                id: folder.clone(),
                title: "Reading".to_owned(),
                children: vec![FolderEntry::Empty],
            }]
        );
        let link = b.add_bookmark(
            &space,
            "https://example.com/",
            "",
            None,
            Some(&folder),
            None,
        );
        let entries = folder_entries(&b.bookmarks, std::slice::from_ref(&link), Some(&folder));
        assert_eq!(
            entries[0],
            FolderEntry::Link {
                id: link,
                title: "https://example.com/".to_owned(),
            }
        );
        assert!(entries.contains(&FolderEntry::Action {
            id: format!("openAll:{folder}"),
            title: "Open All (1)".to_owned(),
        }));
    }

    const MORE_WIDTH: f32 = 26.;
    const OTHER_WIDTH: f32 = 132.;

    /// Simulates the row's available width for bookmark items given pane width and trailing buttons.
    fn row_width(pane_width: f32, has_more: bool, has_other: bool) -> f32 {
        (pane_width
            - BAR_EDGE_PADDING * 2.
            - if has_more { MORE_WIDTH } else { 0. }
            - if has_other { OTHER_WIDTH } else { 0. })
        .max(0.)
    }

    /// Brute-force oracle computing the exact `first_hidden` as the legacy all-items layout would.
    fn oracle_first_hidden(widths: &[f32], pane_width: f32, has_other: bool) -> Option<usize> {
        let first_pass = |avail: f32| -> Option<usize> {
            let mut x = 0.0_f32;
            for (i, &w) in widths.iter().enumerate() {
                x += w;
                if x > avail + 0.5 {
                    return Some(i);
                }
            }
            None
        };
        let without_more = first_pass(row_width(pane_width, false, has_other))?;
        // Once `»` is shown, the row narrows by `MORE_WIDTH`.
        Some(first_pass(row_width(pane_width, true, has_other)).unwrap_or(without_more))
    }

    /// Runs the `plan_bar` + `reconcile_fit` loop to convergence and returns `(frames, max_built, steady_built, state)`.
    fn settle_bar(
        mut state: Option<BarFit>,
        bar_id: &str,
        rev: u64,
        widths: &[f32],
        pane_width: f32,
        has_other: bool,
        font: Option<&str>,
    ) -> (usize, usize, usize, BarFit) {
        let mut frames = 0;
        let mut max_built = 0;
        loop {
            frames += 1;
            assert!(frames <= 8, "bar fit failed to settle within 8 frames");
            let plan = plan_bar(state.as_ref(), bar_id, rev, has_other, pane_width, font);
            let built_count = widths.len().min(plan.build_limit);
            let has_more_beyond = built_count < widths.len();
            max_built = max_built.max(built_count);
            let has_more_button = plan
                .first_hidden
                .is_some_and(|i| i < built_count || has_more_beyond);
            let avail = row_width(pane_width, has_more_button, has_other);
            let mut x = 0.0_f32;
            let mut overflow = None;
            for (i, &w) in widths[..built_count].iter().enumerate() {
                x += w;
                if x > avail + 0.5 {
                    overflow = Some(i);
                    break;
                }
            }
            match reconcile_fit(
                plan,
                || FitKey::new(bar_id, rev, has_other, pane_width, font),
                built_count,
                has_more_beyond,
                overflow,
            ) {
                Some(update) => {
                    state = Some(update.next);
                    if !update.notify {
                        let s = state.unwrap();
                        let steady_plan =
                            plan_bar(Some(&s), bar_id, rev, has_other, pane_width, font);
                        let steady_built = widths.len().min(steady_plan.build_limit);
                        return (frames, max_built, steady_built, s);
                    }
                }
                None => {
                    let s = state.expect("steady state requires prior state");
                    return (frames, max_built, built_count, s);
                }
            }
        }
    }

    #[test]
    fn five_hundred_bookmarks_bound_measurement_and_steady_state_matches_oracle() {
        let widths: Vec<f32> = (0..500)
            .map(|i| 48. + ((i * 37) % 142) as f32) // 48..190 pt realistic bookmark buttons
            .collect();
        let pane_width = 1440.;
        let (frames, max_built, steady_built, state) =
            settle_bar(None, "bar@default", 1, &widths, pane_width, true, None);
        let expected = oracle_first_hidden(&widths, pane_width, true);
        assert_eq!(state.first_hidden, expected);
        assert!(state.settled);
        assert!(frames <= 3, "settled in {frames} frames");
        assert!(
            max_built <= max_candidates(pane_width),
            "initial measurement built {max_built}, expected <= {}",
            max_candidates(pane_width)
        );
        assert_eq!(steady_built, expected.unwrap());
        assert!(steady_built < 25);

        // Next steady-state frame builds ONLY `steady_built` items and skips `cx.defer` (`None`).
        let plan = plan_bar(Some(&state), "bar@default", 1, true, pane_width, None);
        assert!(plan.settled);
        assert_eq!(plan.build_limit, steady_built);
        let avail = row_width(pane_width, true, true);
        let mut x = 0.0_f32;
        let overflow = widths[..steady_built].iter().position(|&w| {
            x += w;
            x > avail + 0.5
        });
        assert_eq!(overflow, None);
        assert_eq!(
            reconcile_fit(
                plan,
                || FitKey::new("bar@default", 1, true, pane_width, None),
                steady_built,
                true,
                None,
            ),
            None
        );
    }

    #[test]
    fn resize_shrink_and_grow_and_all_fit_match_oracle() {
        let widths: Vec<f32> = (0..500).map(|i| 60. + ((i * 29) % 110) as f32).collect();
        let (_, _, _, mut state) = settle_bar(None, "bar@default", 1, &widths, 1440., false, None);
        assert_eq!(
            state.first_hidden,
            oracle_first_hidden(&widths, 1440., false)
        );

        // Shrink 1440 -> 900 -> 480: never builds more than previous `first_hidden`.
        for width in [1420., 900., 480.] {
            let prev = state.first_hidden.unwrap();
            let (_, max_built, steady_built, next) =
                settle_bar(Some(state), "bar@default", 1, &widths, width, false, None);
            assert!(
                max_built <= prev,
                "shrink to {width} built {max_built} > {prev}"
            );
            assert_eq!(
                next.first_hidden,
                oracle_first_hidden(&widths, width, false)
            );
            assert_eq!(steady_built, next.first_hidden.unwrap());
            state = next;
        }

        // Grow 480 -> 960 -> 1440 -> 2200: re-probes bounded prefix and reveals fitting items.
        for width in [960., 1440., 2200.] {
            let (_, max_built, steady_built, next) =
                settle_bar(Some(state), "bar@default", 1, &widths, width, false, None);
            assert!(max_built <= max_candidates(width));
            assert_eq!(
                next.first_hidden,
                oracle_first_hidden(&widths, width, false)
            );
            assert_eq!(steady_built, next.first_hidden.unwrap());
            state = next;
        }

        // Small bar where growing reveals ALL items and hides `»`.
        let small: Vec<f32> = vec![90.; 10];
        let (_, _, _, narrow) = settle_bar(None, "bar@small", 1, &small, 500., false, None);
        assert_eq!(
            narrow.first_hidden,
            oracle_first_hidden(&small, 500., false)
        );
        assert!(narrow.first_hidden.is_some());
        let (_, _, steady_built, wide) =
            settle_bar(Some(narrow), "bar@small", 1, &small, 1200., false, None);
        assert_eq!(wide.first_hidden, None);
        assert!(wide.settled);
        assert_eq!(steady_built, 10);
    }

    #[test]
    fn bookmark_edits_other_toggle_font_and_split_panes_reconcile() {
        let mut widths: Vec<f32> = (0..200).map(|i| 70. + ((i * 19) % 80) as f32).collect();
        let (_, _, _, left_pane) = settle_bar(None, "bar@default", 1, &widths, 720., true, None);
        let (_, _, _, right_pane) = settle_bar(None, "bar@default", 1, &widths, 1100., true, None);
        assert_eq!(
            left_pane.first_hidden,
            oracle_first_hidden(&widths, 720., true)
        );
        assert_eq!(
            right_pane.first_hidden,
            oracle_first_hidden(&widths, 1100., true)
        );
        assert!(left_pane.first_hidden.unwrap() < right_pane.first_hidden.unwrap());

        // Deleting a visible bookmark (rev 2) reveals another bookmark.
        widths.remove(1);
        let (_, _, _, after_delete) =
            settle_bar(Some(left_pane), "bar@default", 2, &widths, 720., true, None);
        assert_eq!(
            after_delete.first_hidden,
            oracle_first_hidden(&widths, 720., true)
        );

        // Hiding "Other Bookmarks" (`has_other: false`) widens the row and reveals more items.
        let (_, _, _, no_other) = settle_bar(
            Some(after_delete.clone()),
            "bar@default",
            2,
            &widths,
            720.,
            false,
            None,
        );
        assert_eq!(
            no_other.first_hidden,
            oracle_first_hidden(&widths, 720., false)
        );
        assert!(no_other.first_hidden.unwrap() >= after_delete.first_hidden.unwrap());

        // Switching UI font invalidates steady state so new glyph widths are measured.
        let font_plan = plan_bar(Some(&no_other), "bar@default", 2, false, 720., Some("mono"));
        assert!(!font_plan.settled);
        assert!(font_plan.probed_full);

        // Deleting down to 3 items transitions `first_hidden` to `None`.
        widths.truncate(3);
        let (_, _, _, few) =
            settle_bar(Some(no_other), "bar@default", 3, &widths, 720., false, None);
        assert_eq!(few.first_hidden, None);
        assert!(few.settled);
    }

    #[test]
    fn defensive_probe_expands_if_items_are_narrower_than_min_width() {
        let tiny_widths = vec![10.; 120];
        let (_, max_built, _, state) =
            settle_bar(None, "bar@tiny", 1, &tiny_widths, 800., false, None);
        assert_eq!(
            state.first_hidden,
            oracle_first_hidden(&tiny_widths, 800., false)
        );
        assert!(max_built > max_candidates(800.));
    }

    #[test]
    fn prefix_overflow_and_stop_map_helpers_match_full_children() {
        let (mut b, w, _) = browser("");
        let space = bookmark_space_id(&b, &w);
        let r = roots(&b, &w);
        let bar = r.bar.unwrap();
        let other = r.other.unwrap();
        assert!(!folder_has_children(&b.bookmarks, &other));
        b.add_bookmark(
            &space,
            "https://other.example/",
            "Other",
            None,
            Some(&other),
            None,
        );
        assert!(folder_has_children(&b.bookmarks, &other));

        for i in 0..50 {
            b.add_bookmark(
                &space,
                &format!("https://example.com/{i}"),
                &format!("Site {i}"),
                None,
                Some(&bar),
                None,
            );
        }
        let all_ids: Vec<String> = b
            .bookmarks
            .folder_children(&bar)
            .into_iter()
            .map(|n| n.id().to_owned())
            .collect();
        let (prefix, has_more) = folder_children_prefix(&b.bookmarks, &bar, 14);
        assert!(has_more);
        assert_eq!(prefix.len(), 14);
        let prefix_ids: Vec<String> = prefix.iter().map(|n| n.id().to_owned()).collect();
        assert_eq!(prefix_ids, all_ids[..14]);
        assert_eq!(overflow_child_ids(&b.bookmarks, &bar, 14), all_ids[14..]);

        let (all_prefix, more_after_all) = folder_children_prefix(&b.bookmarks, &bar, 60);
        assert!(!more_after_all);
        assert_eq!(all_prefix.len(), 50);

        let mut buttons: HashMap<String, usize> = HashMap::new();
        let mut next_handle = 0usize;
        let shown: Vec<String> = all_ids[..14].to_vec();
        let (stop, idx) = sync_stop_map(&mut buttons, Some(&shown[5]), &shown, || {
            next_handle += 1;
            next_handle
        });
        assert_eq!(stop, 5);
        assert_eq!(buttons.len(), 14);
        assert_eq!(idx.get(&shown[5]), Some(&5));
        assert_eq!(idx.get(&all_ids[20]), None);

        // Shrinking visible buttons prunes hidden handles and preserves surviving ones.
        let kept_handle = buttons[&shown[2]];
        let shrunk = all_ids[..8].to_vec();
        let (stop2, idx2) = sync_stop_map(&mut buttons, Some(&shown[10]), &shrunk, || {
            next_handle += 1;
            next_handle
        });
        assert_eq!(stop2, 0);
        assert_eq!(buttons.len(), 8);
        assert_eq!(buttons[&shown[2]], kept_handle);
        assert_eq!(idx2.len(), 8);
    }
}
