//! A live folder's rows in the sidebar's keyboard order, and their arrow/Return actions.

use bay_live::rows::BlockRow;
use bay_live::store::FolderPatch;
use gpui::{App, Entity};

use crate::app::Shell;

pub type Entry = (String, Option<String>, Option<bool>);

pub fn row_key(folder: &str, row: &BlockRow) -> Option<String> {
    Some(match row {
        BlockRow::Header => format!("l:{folder}"),
        BlockRow::Item { item, .. } => format!("li:{folder}|{}", item.id),
        BlockRow::Stack { id, .. } => format!("ls:{folder}|{id}"),
        BlockRow::More { section, .. } => format!("lm:{folder}|{section}"),
        BlockRow::Stray(tab) => format!("t:{tab}"),
        BlockRow::Completed { .. } => format!("lc:{folder}"),
        BlockRow::CompletedItem(item) => format!("lx:{folder}|{}", item.item.id),
        _ => return None,
    })
}

pub fn entries(b: &bay_state::Browser, window: &str, folder: &str) -> Vec<Entry> {
    let parent = format!("l:{folder}");
    let collapsed = super::read(|s| s.folders.get(folder).is_some_and(|f| f.collapsed));
    let mut out = vec![(parent.clone(), None, Some(collapsed))];
    for placed in super::raw_block_of(b, window, None, folder).rows {
        let Some(key) = row_key(folder, &placed.row) else {
            continue;
        };
        let (group, folded) = match &placed.row {
            BlockRow::Header => continue,
            BlockRow::Item { stack, .. } => {
                (stack.as_ref().map(|id| format!("ls:{folder}|{id}")), None)
            }
            BlockRow::Stack { collapsed, .. } => (None, Some(*collapsed)),
            BlockRow::Completed { open, .. } => (None, Some(!open)),
            BlockRow::CompletedItem(_) => (Some(format!("lc:{folder}")), None),
            _ => (None, None),
        };
        out.push((key, group.or_else(|| Some(parent.clone())), folded));
    }
    out
}

pub fn bounds(b: &bay_state::Browser, window: &str, key: &str) -> Option<(String, f64, f64)> {
    let block = block_key(key)?;
    let folder = block.strip_prefix("l:")?;
    let row = super::block_of(b, window, None, folder)
        .rows
        .into_iter()
        .find(|r| row_key(folder, &r.row).as_deref() == Some(key))?;
    Some((block, row.y, row.height))
}

pub fn fold(key: &str, collapsed: bool, cx: &mut App) -> bool {
    if let Some(id) = key.strip_prefix("l:") {
        super::update_folder(
            id,
            FolderPatch {
                collapsed: Some(collapsed),
                ..Default::default()
            },
            cx,
        );
    } else if let Some((_, stack)) = key.strip_prefix("ls:").and_then(|k| k.split_once('|')) {
        super::change(cx, |s| {
            s.expanded_stacks.insert(stack.to_owned(), !collapsed);
        });
    } else if let Some(folder) = key.strip_prefix("lc:") {
        super::with(|m| {
            if collapsed {
                m.completed_open.remove(folder);
            } else {
                m.completed_open.insert(folder.to_owned());
            }
        });
        cx.refresh_windows();
    } else {
        return false;
    }
    true
}

pub enum Opened {
    Page,
    Rows(String),
}

pub fn open(shell: &Entity<Shell>, window: &str, key: &str, cx: &mut App) -> Option<Opened> {
    let (kind, value) = key.split_once(':')?;
    let (folder, id) = value.split_once('|')?;
    match kind {
        "li" | "lx" => {
            let item = super::read(|s| {
                if kind == "lx" {
                    s.completed
                        .get(folder)?
                        .iter()
                        .find(|c| c.item.id == id)
                        .map(|c| c.item.clone())
                } else {
                    s.find_item(folder, id).cloned()
                }
            });
            let item = item?;
            super::open_item(shell, window, folder, &item, false, cx);
            Some(Opened::Page)
        }
        "lm" => {
            let rows = entries(&shell.read(cx).store, window, folder);
            let previous = rows
                .iter()
                .position(|(row, _, _)| row == key)
                .and_then(|at| at.checked_sub(1))
                .map(|at| rows[at].0.clone())
                .unwrap_or_else(|| format!("l:{folder}"));
            super::change(cx, |s| {
                s.show_all.insert(format!("{folder}:{id}"), true);
            });
            Some(Opened::Rows(previous))
        }
        _ => None,
    }
}

pub fn tab_id(b: &bay_state::Browser, window: &str, key: &str) -> Option<String> {
    let (kind, id) = key.split_once(':')?;
    if !matches!(kind, "li" | "lx") {
        return None;
    }
    let (folder, item) = id.split_once('|')?;
    super::item_tab(b, window, folder, item)
}

pub fn block_key(key: &str) -> Option<String> {
    let (kind, value) = key.split_once(':')?;
    matches!(kind, "li" | "ls" | "lm" | "lc" | "lx")
        .then(|| format!("l:{}", value.split('|').next().unwrap_or(value)))
}
