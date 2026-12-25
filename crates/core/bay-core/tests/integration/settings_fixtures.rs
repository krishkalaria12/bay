//! The Settings contexts recorded in `fixtures/settings.jsonl` drive the core's own invariants: every page builds with
//! unique row ids and test ids, a row that opens a page opens one below it, and the index and a page come whole for the
//! apps.

use bay_core::settings::{
    IndexCounts, RowKind, SettingsAction, SettingsContext, SettingsPage, sections,
};
use serde_json::Value;

fn every_context() -> Vec<SettingsContext> {
    include_str!("../../fixtures/settings.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["fn"] == "context")
        .map(|line| serde_json::from_value(line["ctx"].clone()).unwrap())
        .collect()
}

#[test]
fn every_page_builds_with_unique_rows_and_test_ids() {
    for ctx in every_context() {
        for page in bay_core::settings::SETTINGS_PAGES {
            let rows: Vec<_> = sections(page, &ctx)
                .into_iter()
                .flat_map(|section| section.rows)
                .collect();
            let ids: std::collections::HashSet<_> = rows.iter().map(|row| &row.id).collect();
            let test_ids: std::collections::HashSet<_> =
                rows.iter().map(|row| &row.test_id).collect();
            assert_eq!(ids.len(), rows.len(), "{page:?}: row ids");
            assert_eq!(test_ids.len(), rows.len(), "{page:?}: test ids");
        }
    }
}

#[test]
fn a_row_that_opens_a_page_opens_one_whose_parent_is_the_page_it_is_on() {
    for ctx in every_context() {
        for page in bay_core::settings::SETTINGS_PAGES {
            for row in sections(page, &ctx)
                .into_iter()
                .flat_map(|section| section.rows)
            {
                if let RowKind::Page { page: opened, .. } = row.kind {
                    assert_eq!(opened.parent(), Some(page), "{page:?} → {opened:?}");
                }
            }
        }
    }
}

#[test]
fn the_index_and_a_page_come_whole_for_the_apps() {
    let ctx = every_context().remove(0);
    let counts = IndexCounts {
        bookmarks: 0,
        history: 3,
        downloads: 1,
        crashes: 0,
    };
    let index = bay_core::settings::settings_index(ctx.clone(), counts);
    assert_eq!(index.len(), 4);
    assert_eq!(index[0][1].value.as_deref(), Some("Google"));
    assert_eq!(index[3][0].tile.icon, "mark");
    let page = bay_core::settings::settings_page(SettingsPage::Language, ctx);
    assert_eq!(page.parent, Some(SettingsPage::General));
    assert!(page.blurb.is_none());
    assert_eq!(
        bay_core::settings::settings_path(SettingsPage::Language),
        [SettingsPage::General, SettingsPage::Language]
    );
}

/// Rows whose action can't be taken back ask first, in words of their own.
#[test]
fn rows_that_lose_something_ask_first() {
    for ctx in every_context() {
        for page in bay_core::settings::SETTINGS_PAGES {
            for row in sections(page, &ctx)
                .into_iter()
                .flat_map(|section| section.rows)
            {
                let RowKind::Action { action } = &row.kind else {
                    continue;
                };
                let loses = matches!(
                    action,
                    SettingsAction::ClearData
                        | SettingsAction::ForgetLogin { .. }
                        | SettingsAction::LeaveSync
                );
                assert_eq!(row.confirm.is_some(), loses, "{page:?}: {}", row.id);
                if let Some(confirm) = row.confirm {
                    assert!(!confirm.detail.contains('{'), "{}", confirm.detail);
                }
            }
        }
    }
}
