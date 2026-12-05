//! A live folder's rows in the sidebar (activity/rows.ts folderRows, sidebar/LiveFolderBlock.tsx): section titles,
//! items, stacks of pull requests, Show More, the note when it has nothing, its tabs whose items left, and the
//! completed footer, with each row's place in the block.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::store::LiveState;
use crate::types::{CompletedItem, FolderKind, LiveItem, Section};

/// How many items a section shows before Show More (LIVE_PAGE_SIZE).
pub const LIVE_PAGE_SIZE: usize = 8;
pub const ROW_HEIGHT: f64 = 36.;
pub const ROW_GAP: f64 = 2.;
/// The block's inset around its rows (LIVE_FOLDER_PAD), and its border.
pub const PAD: f64 = 2.;
pub const BORDER: f64 = 0.5;
pub const SECTION_HEIGHT: f64 = 22.;
pub const MORE_HEIGHT: f64 = 26.;
pub const STACK_HEIGHT: f64 = 26.;
pub const NOTE_HEIGHT: f64 = 28.;
pub const COMPLETED_HEIGHT: f64 = 24.;
pub const COMPLETED_ROW_HEIGHT: f64 = 28.;
pub const STACK_INDENT: f64 = 10.;
/// How long a completed item stays in the footer.
pub const COMPLETED_SHOWN_MS: i64 = 24 * 3_600_000;

/// A section's title over its items (SECTION_TITLES): the person's own have none.
pub fn section_title(section: Section) -> Option<&'static str> {
    match section {
        Section::Authored => None,
        Section::Review => Some("Review Requests"),
        Section::Team => Some("Team Review Requests"),
    }
}

fn section_key(section: Section) -> &'static str {
    match section {
        Section::Authored => "authored",
        Section::Review => "review",
        Section::Team => "team",
    }
}

/// One of folder_rows' rows (FolderRow).
#[derive(Clone, Debug, PartialEq)]
pub enum FolderRow {
    Item(Box<LiveItem>),
    Stack {
        id: String,
        repo: String,
        items: Vec<LiveItem>,
    },
    Header(&'static str),
    More {
        section: String,
        count: usize,
    },
}

impl FolderRow {
    pub fn key(&self) -> String {
        match self {
            FolderRow::Item(it) => it.id.clone(),
            FolderRow::Stack { id, .. } => id.clone(),
            FolderRow::Header(title) => format!("h:{title}"),
            FolderRow::More { section, .. } => format!("m:{section}"),
        }
    }
}

/// A folder's items as rows (folderRows): by section, each section's stacks together, `page` at most unless shown all.
pub fn folder_rows(
    folder_id: &str,
    kind: FolderKind,
    items: &[LiveItem],
    show_all: &dyn Fn(&str) -> bool,
    page: usize,
) -> Vec<FolderRow> {
    let sections: Vec<(&str, Option<Section>, Vec<&LiveItem>)> = match kind {
        FolderKind::PullRequests => [Section::Authored, Section::Review, Section::Team]
            .into_iter()
            .map(|s| {
                (
                    section_key(s),
                    Some(s),
                    items
                        .iter()
                        .filter(|it| it.section_or_authored() == s)
                        .collect(),
                )
            })
            .collect(),
        FolderKind::Documents => vec![("documents", None, items.iter().collect())],
    };
    let mut rows = Vec::new();
    for (key, section, members) in sections {
        if members.is_empty() {
            continue;
        }
        if let Some(title) = section.and_then(section_title) {
            rows.push(FolderRow::Header(title));
        }
        let mut entries = Vec::new();
        let mut stacked = HashSet::new();
        for it in &members {
            let Some(stack) = it.pr.as_ref().and_then(|p| p.stack.as_ref()) else {
                entries.push(FolderRow::Item(Box::new((*it).clone())));
                continue;
            };
            if !stacked.insert(stack.id.clone()) {
                continue;
            }
            let mut in_stack: Vec<LiveItem> = members
                .iter()
                .filter(|m| {
                    m.pr.as_ref()
                        .and_then(|p| p.stack.as_ref())
                        .is_some_and(|s| s.id == stack.id)
                })
                .map(|m| (*m).clone())
                .collect();
            in_stack.sort_by_key(|m| {
                m.pr.as_ref()
                    .and_then(|p| p.stack.as_ref())
                    .map_or(0, |s| s.position)
            });
            entries.push(FolderRow::Stack {
                id: stack.id.clone(),
                repo: it.pr.as_ref().map(|p| p.repo.clone()).unwrap_or_default(),
                items: in_stack,
            });
        }
        let all = show_all(&format!("{folder_id}:{key}"));
        let more = entries.len().saturating_sub(page);
        if !all {
            entries.truncate(page);
        }
        rows.extend(entries);
        if !all && more > 0 {
            rows.push(FolderRow::More {
                section: key.to_owned(),
                count: more,
            });
        }
    }
    rows
}

/// What a row of the block is.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockRow {
    Header,
    Section(&'static str),
    /// An item; `stack`: the stack it's set in under.
    Item {
        item: LiveItem,
        stack: Option<String>,
    },
    Stack {
        id: String,
        repo: String,
        count: usize,
        collapsed: bool,
    },
    More {
        section: String,
        count: usize,
    },
    /// Loading, the error, or that there's nothing.
    Note,
    /// A tab opened from the folder whose item left it.
    Stray(String),
    Completed {
        count: usize,
        open: bool,
    },
    CompletedItem(CompletedItem),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedRow {
    pub row: BlockRow,
    /// From the block's top (its border included).
    pub y: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockLayout {
    pub rows: Vec<PlacedRow>,
    pub height: f64,
}

/// What the window shows of the folder: its tabs whose items left it, the item or stray it shows now.
#[derive(Clone, Debug, Default)]
pub struct BlockView<'a> {
    pub strays: &'a [String],
    pub active_item: Option<&'a str>,
    pub active_stray: Option<&'a str>,
    /// The completed footer is open (the pointer is on it).
    pub completed_open: bool,
    pub now: i64,
}

/// The items completed in the last day and done leaving the list (useCompletedShown).
pub fn completed_shown(state: &LiveState, folder_id: &str, now: i64) -> Vec<CompletedItem> {
    let completing = state.completing.get(folder_id);
    state
        .completed
        .get(folder_id)
        .map(|list| {
            list.iter()
                .filter(|c| {
                    now - c.at < COMPLETED_SHOWN_MS
                        && !completing.is_some_and(|ids| ids.contains(&c.item.id))
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// The block's rows, top to bottom, and its height (LiveFolderBlock). A collapsed folder keeps only the row of the
/// window's shown tab (its stack, for an item in one).
pub fn block_layout(state: &LiveState, folder_id: &str, view: &BlockView) -> BlockLayout {
    let Some(folder) = state.folders.get(folder_id) else {
        return BlockLayout::default();
    };
    let show_all = |key: &str| state.show_all.get(key).copied().unwrap_or(false);
    let finishing: HashSet<&str> = state
        .completed
        .get(folder_id)
        .into_iter()
        .flatten()
        .filter(|c| {
            state
                .completing
                .get(folder_id)
                .is_some_and(|ids| ids.contains(&c.item.id))
                && view.now.saturating_sub(c.at) >= crate::refresh::COMPLETION_MS as i64 - 420
        })
        .map(|c| c.item.id.as_str())
        .collect();
    let items: Cow<'_, [LiveItem]> = if finishing.is_empty() {
        Cow::Borrowed(state.items_of(folder_id))
    } else {
        Cow::Owned(
            state
                .items_of(folder_id)
                .iter()
                .filter(|item| !finishing.contains(item.id.as_str()))
                .cloned()
                .collect(),
        )
    };
    let rows = folder_rows(folder_id, folder.kind, &items, &show_all, LIVE_PAGE_SIZE);
    // Each entry: its key and its rows (a stack's items, the completed footer's, go with it).
    let mut entries: Vec<(String, Vec<(BlockRow, f64)>)> = Vec::new();
    if rows.is_empty() && finishing.is_empty() {
        entries.push(("note".into(), vec![(BlockRow::Note, NOTE_HEIGHT)]));
    }
    for row in &rows {
        let parts = match row {
            FolderRow::Header(title) => vec![(BlockRow::Section(title), SECTION_HEIGHT)],
            FolderRow::More { section, count } => vec![(
                BlockRow::More {
                    section: section.clone(),
                    count: *count,
                },
                MORE_HEIGHT,
            )],
            FolderRow::Item(item) => vec![(
                BlockRow::Item {
                    item: (**item).clone(),
                    stack: None,
                },
                ROW_HEIGHT,
            )],
            FolderRow::Stack { id, repo, items } => {
                let collapsed = state.expanded_stacks.get(id) == Some(&false);
                let mut parts = vec![(
                    BlockRow::Stack {
                        id: id.clone(),
                        repo: repo.clone(),
                        count: items.len(),
                        collapsed,
                    },
                    STACK_HEIGHT,
                )];
                if !collapsed {
                    parts.extend(items.iter().map(|it| {
                        (
                            BlockRow::Item {
                                item: it.clone(),
                                stack: Some(id.clone()),
                            },
                            ROW_HEIGHT,
                        )
                    }));
                }
                parts
            }
        };
        entries.push((row.key(), parts));
    }
    for tab in view.strays {
        entries.push((
            format!("stray:{tab}"),
            vec![(BlockRow::Stray(tab.clone()), ROW_HEIGHT)],
        ));
    }
    let completed = completed_shown(state, folder_id, view.now);
    if !completed.is_empty() {
        let mut parts = vec![(
            BlockRow::Completed {
                count: completed.len(),
                open: view.completed_open,
            },
            COMPLETED_HEIGHT,
        )];
        if view.completed_open {
            parts.extend(
                completed
                    .into_iter()
                    .take(8)
                    .map(|c| (BlockRow::CompletedItem(c), COMPLETED_ROW_HEIGHT)),
            );
        }
        entries.push(("completed".into(), parts));
    }
    let keep: Option<String> = if let Some(stray) = view.active_stray {
        Some(format!("stray:{stray}"))
    } else {
        view.active_item.and_then(|active| {
            rows.iter()
                .find(|r| match r {
                    FolderRow::Item(it) => it.id == active,
                    FolderRow::Stack { items, .. } => items.iter().any(|i| i.id == active),
                    _ => false,
                })
                .map(FolderRow::key)
        })
    };
    if folder.collapsed {
        entries.retain(|(key, _)| Some(key) == keep.as_ref());
    }
    let mut out = BlockLayout::default();
    let mut y = BORDER;
    out.rows.push(PlacedRow {
        row: BlockRow::Header,
        y,
        height: ROW_HEIGHT,
    });
    y += ROW_HEIGHT;
    let mut first = true;
    for (_, parts) in entries {
        for (row, height) in parts {
            if !first {
                y += ROW_GAP;
            }
            first = false;
            out.rows.push(PlacedRow { row, y, height });
            y += height;
        }
    }
    if !first {
        y += PAD;
    }
    out.height = y + BORDER;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Mergeable, PullRequestInfo, Stack};

    fn item(id: &str, section: Section, stack: Option<(&str, usize)>) -> LiveItem {
        LiveItem {
            id: id.into(),
            source: "github".into(),
            url: String::new(),
            title: id.into(),
            subtitle: String::new(),
            icon: None,
            updated_at: 0,
            section: Some(section),
            pr: Some(PullRequestInfo {
                number: 1,
                repo: "acme/browser".into(),
                author: "me".into(),
                author_avatar: None,
                draft: false,
                head_ref: String::new(),
                base_ref: String::new(),
                review: None,
                mergeable: Mergeable::Unknown,
                checks: vec![],
                comments: 0,
                unresolved_threads: 0,
                additions: 0,
                deletions: 0,
                changed_files: 0,
                approved_by: None,
                stack: stack.map(|(id, position)| Stack {
                    id: id.into(),
                    position,
                    size: 2,
                }),
            }),
            doc: None,
        }
    }

    #[test]
    fn rows_by_section_with_stacks_and_show_more() {
        let mut items = vec![
            item("s2", Section::Authored, Some(("stack:s1", 2))),
            item("s1", Section::Authored, Some(("stack:s1", 1))),
        ];
        items.extend((0..9).map(|i| item(&format!("r{i}"), Section::Review, None)));
        let none = |_: &str| false;
        let rows = folder_rows("f", FolderKind::PullRequests, &items, &none, LIVE_PAGE_SIZE);
        let FolderRow::Stack { items: stacked, .. } = &rows[0] else {
            panic!("a stack first");
        };
        assert_eq!(
            stacked.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["s1", "s2"]
        );
        assert_eq!(rows[1], FolderRow::Header("Review Requests"));
        assert_eq!(
            rows.last(),
            Some(&FolderRow::More {
                section: "review".into(),
                count: 1
            })
        );
        let all = |key: &str| key == "f:review";
        assert_eq!(
            folder_rows("f", FolderKind::PullRequests, &items, &all, LIVE_PAGE_SIZE).len(),
            11
        );
    }

    #[test]
    fn completed_rows_start_folding_before_the_completion_record_is_removed() {
        let mut state = LiveState::default();
        let id = state.create_folder("f".into(), "sp", FolderKind::PullRequests, None, 0);
        let page = item("a", Section::Authored, None);
        state.items.insert(id.clone(), vec![page.clone()]);
        state.completing.insert(id.clone(), vec![page.id.clone()]);
        state.completed.insert(
            id.clone(),
            vec![CompletedItem {
                item: page,
                state: crate::CompletionState::Merged,
                at: 1000,
            }],
        );
        let before = block_layout(
            &state,
            &id,
            &BlockView {
                now: 3000,
                ..Default::default()
            },
        );
        assert!(
            before
                .rows
                .iter()
                .any(|r| matches!(r.row, BlockRow::Item { .. }))
        );
        let folding = block_layout(
            &state,
            &id,
            &BlockView {
                now: 3200,
                ..Default::default()
            },
        );
        assert!(
            !folding
                .rows
                .iter()
                .any(|r| matches!(r.row, BlockRow::Item { .. } | BlockRow::Note))
        );
        assert!(state.completing.contains_key(&id));
    }

    #[test]
    fn the_block_folds_around_the_shown_tab() {
        let mut s = LiveState::default();
        let id = s.create_folder("f".into(), "sp", FolderKind::PullRequests, None, 0);
        let empty = block_layout(&s, &id, &BlockView::default());
        assert_eq!(empty.rows[1].row, BlockRow::Note);
        assert_eq!(
            empty.height,
            BORDER + ROW_HEIGHT + NOTE_HEIGHT + PAD + BORDER
        );
        s.items.insert(
            id.clone(),
            vec![
                item("a", Section::Authored, None),
                item("b", Section::Authored, None),
            ],
        );
        let open = block_layout(&s, &id, &BlockView::default());
        assert_eq!(open.rows.len(), 3);
        assert_eq!(open.rows[2].y, BORDER + ROW_HEIGHT + ROW_HEIGHT + ROW_GAP);
        s.folders.get_mut(&id).unwrap().collapsed = true;
        let closed = block_layout(&s, &id, &BlockView::default());
        assert_eq!(closed.rows.len(), 1);
        assert_eq!(closed.height, BORDER + ROW_HEIGHT + BORDER);
        let kept = block_layout(
            &s,
            &id,
            &BlockView {
                active_item: Some("b"),
                ..Default::default()
            },
        );
        assert!(matches!(&kept.rows[1].row, BlockRow::Item { item, .. } if item.id == "b"));
    }

    #[test]
    fn strays_and_the_completed_footer_go_last() {
        let mut s = LiveState::default();
        let id = s.create_folder("f".into(), "sp", FolderKind::Documents, None, 0);
        s.items
            .insert(id.clone(), vec![item("a", Section::Authored, None)]);
        s.completed.insert(
            id.clone(),
            vec![CompletedItem {
                item: item("old", Section::Authored, None),
                state: crate::types::CompletionState::Merged,
                at: 0,
            }],
        );
        let strays = ["t1".to_owned()];
        let rows = block_layout(
            &s,
            &id,
            &BlockView {
                strays: &strays,
                completed_open: true,
                now: 10,
                ..Default::default()
            },
        )
        .rows;
        assert!(matches!(rows[2].row, BlockRow::Stray(_)));
        assert_eq!(
            rows[3].row,
            BlockRow::Completed {
                count: 1,
                open: true
            }
        );
        assert!(matches!(rows[4].row, BlockRow::CompletedItem(_)));
        let later = block_layout(
            &s,
            &id,
            &BlockView {
                now: COMPLETED_SHOWN_MS + 1,
                ..Default::default()
            },
        );
        assert_eq!(later.rows.len(), 2, "a day later it's no longer shown");
    }
}
