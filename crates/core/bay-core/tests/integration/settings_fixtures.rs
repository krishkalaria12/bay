//! The Settings contexts recorded in `fixtures/settings.jsonl` drive the core's own invariants: every row has its place,
//! is found by walking the pages and by searching for it in every language, and asks first when it loses something.

use std::collections::HashSet;

use bay_core::i18n::{LOCALE_IDS, catalog};
use bay_core::settings::{
    ChoicePreview, EngineClears, RowKind, RowReport, RowStatus, SETTINGS_PAGES, SettingsAction,
    SettingsConfirm, SettingsContext, SettingsPage, SettingsRow, SettingsSection,
    custom_engine_action, settings_index, settings_page, settings_path, settings_search,
};
use bay_core::store::{ClearChoice, ClearKind, ClearRange};
use serde_json::Value;

fn every_context() -> Vec<SettingsContext> {
    include_str!("../../fixtures/settings.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["fn"] == "context")
        .map(|line| serde_json::from_value(line["ctx"].clone()).unwrap())
        .collect()
}

fn context(locale: &str) -> SettingsContext {
    let mut ctx = every_context().remove(0);
    ctx.locale = locale.into();
    ctx
}

fn sections(page: SettingsPage, ctx: &SettingsContext) -> Vec<SettingsSection> {
    settings_page(page, ctx.clone()).sections
}

fn rows(page: SettingsPage, ctx: &SettingsContext) -> Vec<SettingsRow> {
    sections(page, ctx)
        .into_iter()
        .flat_map(|section| section.rows)
        .collect()
}

fn row(page: SettingsPage, id: &str, ctx: &SettingsContext) -> SettingsRow {
    let mut rows = rows(page, ctx);
    let at = rows
        .iter()
        .position(|row| row.id == id)
        .unwrap_or_else(|| panic!("{page:?} has no {id}"));
    rows.swap_remove(at)
}

/// The pages reached from the index by tapping rows.
fn walk(ctx: &SettingsContext) -> Vec<SettingsPage> {
    let mut found: Vec<SettingsPage> = settings_index(ctx.clone())
        .into_iter()
        .flatten()
        .map(|row| row.page)
        .collect();
    let mut at = 0;
    while at < found.len() {
        for row in rows(found[at], ctx) {
            if let RowKind::Page { page } = row.kind {
                found.push(page);
            }
        }
        at += 1;
    }
    found
}

/// Where every row of Settings is: its page, its id and the words it is known by.
const PLACES: [(SettingsPage, &str, &str); 41] = {
    use SettingsPage as P;
    [
        (P::Sync, "now", "sync.now"),
        (P::Sync, "type.tabs", "sync.type.tabs"),
        (P::Sync, "type.bookmarks", "sync.type.bookmarks"),
        (P::Sync, "type.history", "sync.type.history"),
        (P::Sync, "leave", "sync.leave"),
        (P::General, "defaultBrowser", "settings.defaultBrowser"),
        (P::General, "language", "settings.language"),
        (P::General, "swipe", "settings.swipe"),
        (P::General, "pullToRefresh", "settings.pullToRefresh"),
        (P::General, "appLinks", "settings.appLinks"),
        (P::General, "import", "settings.import"),
        (P::General, "importPreferences", "preferences.import"),
        (P::General, "exportPreferences", "preferences.export"),
        (P::Appearance, "theme", "settings.group.theme"),
        (P::Appearance, "wallpaper", "settings.wallpaper"),
        (P::Appearance, "appIcon", "settings.group.appIcon"),
        (P::Tabs, "openSearchOnLaunch", "settings.searchOnLaunch"),
        (P::Tabs, "startPage", "settings.startPageAfter"),
        (P::Tabs, "start.essentials", "settings.start.essentials"),
        (P::Tabs, "start.recent", "settings.start.recent"),
        (P::Tabs, "start.bookmarks", "settings.bookmarks"),
        (P::Tabs, "start.devices", "settings.start.devices"),
        (P::Tabs, "archive", "settings.archiveInactive"),
        (P::Tabs, "export", "settings.exportTabs"),
        (P::Search, "engine", "settings.searchEngine"),
        (P::Search, "suggestions", "settings.searchSuggestions"),
        (P::Search, "siteShortcuts", "siteSearch.title"),
        (P::Websites, "textSize", "settings.pageZoom"),
        (P::Websites, "siteFont", "settings.siteFont"),
        (P::Websites, "shorts", "settings.youtube.shorts"),
        (P::Websites, "suggestions", "settings.youtube.suggestions"),
        (P::Websites, "distractions", "settings.youtube.distractions"),
        (P::Privacy, "blockContent", "settings.blockContent"),
        (P::Privacy, "skipAmp", "settings.skipAmp"),
        (P::Privacy, "lockPrivate", "settings.lockPrivate"),
        (P::Privacy, "clearData", "settings.clearData"),
        (P::WhatsSent, "telemetry", "settings.telemetry"),
        (P::WhatsSent, "dailyCount", "settings.dailyCount"),
        (P::About, "report", "settings.reportProblem"),
        (P::About, "source", "settings.about.source"),
        (P::About, "showWelcome", "settings.showWelcome"),
    ]
};

#[test]
fn every_row_is_in_its_place_and_found_by_walking_and_by_searching() {
    for locale in LOCALE_IDS {
        let mut ctx = context(locale);
        ctx.prefs.blocking_paused_hosts = vec!["shop.example".into()];
        let words = catalog(locale.into());
        let walked = walk(&ctx);
        assert_eq!(
            walked.iter().collect::<HashSet<_>>().len(),
            walked.len(),
            "one way to each page"
        );
        for (page, id, key) in PLACES {
            assert!(walked.contains(&page), "{page:?} is reached");
            let label = &words[key];
            assert_eq!(&row(page, id, &ctx).label, label, "{locale}: {id}");

            let groups = settings_search(label, ctx.clone());
            let group = groups.iter().find(|group| group.id == page.name());
            let group = group.unwrap_or_else(|| panic!("{locale}: {label} finds {page:?}"));
            assert_eq!(group.pages, settings_path(page));
            assert!(
                group.results.iter().any(|found| found.row.id == id),
                "{locale}: {label}"
            );
        }
        let paused = settings_search("shop.exam", ctx.clone());
        assert_eq!(paused[0].results[0].row.id, "paused.shop.example");
    }
}

#[test]
fn every_page_is_reached_one_way_or_the_other_state_of_sync() {
    let on = context("en");
    let off = every_context()
        .into_iter()
        .find(|ctx| ctx.sync.devices.is_empty())
        .unwrap();
    let reached: HashSet<_> = walk(&on).into_iter().chain(walk(&off)).collect();
    assert_eq!(reached.len(), SETTINGS_PAGES.len());
}

#[test]
fn the_index_has_four_cards_of_nine_pages() {
    for ctx in every_context() {
        let index = settings_index(ctx);
        let sizes: Vec<_> = index.iter().map(Vec::len).collect();
        assert_eq!(sizes, [1, 4, 3, 1]);
        assert_eq!(index[3][0].tile.icon, "mark");
        assert!(index.iter().flatten().all(|row| !row.title.is_empty()));
    }
    let mut ctx = context("en");
    let value = |ctx: &SettingsContext, card: usize, at: usize| {
        settings_index(ctx.clone())[card][at].value.clone()
    };
    assert_eq!(value(&ctx, 1, 3).as_deref(), Some("Google"));
    assert_eq!(value(&ctx, 2, 0), None);
    ctx.prefs.text_size = 120;
    assert_eq!(value(&ctx, 2, 0).as_deref(), Some("120%"));
}

#[test]
fn every_page_builds_with_unique_rows_icons_and_words() {
    let icons: Value =
        serde_json::from_str(include_str!("../../../../../packages/design/icons.json")).unwrap();
    let icons = icons.as_object().unwrap();
    for mut ctx in every_context() {
        for ranged in [false, true] {
            ctx.engine_clears = EngineClears {
                ranged,
                cache_alone: ranged,
            };
            for page in SETTINGS_PAGES {
                let rows = rows(page, &ctx);
                let ids: HashSet<_> = rows.iter().map(|row| &row.id).collect();
                let test_ids: HashSet<_> = rows.iter().map(|row| &row.test_id).collect();
                assert_eq!(ids.len(), rows.len(), "{page:?}: row ids");
                assert_eq!(test_ids.len(), rows.len(), "{page:?}: test ids");
                for row in &rows {
                    let known = row.icon == "mark" || icons.contains_key(&row.icon);
                    assert!(known, "{page:?} {}: no icon {}", row.id, row.icon);
                    let said = [Some(&row.label), row.detail.as_ref(), row.value.as_ref()];
                    for text in said.into_iter().flatten() {
                        assert!(!text.contains('{') && !text.is_empty(), "{text}");
                        assert!(!text.starts_with("settings."), "{text}");
                    }
                    if let RowKind::Page { page: opened } = row.kind {
                        assert_eq!(opened.parent(), Some(page), "{page:?} → {opened:?}");
                    }
                    if let RowKind::Choices {
                        options, custom, ..
                    } = &row.kind
                    {
                        let chosen = options.iter().any(|option| option.selected)
                            || custom.as_ref().is_some_and(|custom| custom.selected);
                        let ids: HashSet<_> = options.iter().map(|option| &option.id).collect();
                        assert_eq!(ids.len(), options.len(), "{}", row.id);
                        assert_eq!(row.value.is_some(), chosen, "{} names its choice", row.id);
                    }
                }
            }
        }
    }
}

#[test]
fn a_page_comes_whole_for_the_apps() {
    let ctx = context("en");
    let page = settings_page(SettingsPage::WhatsSent, ctx.clone());
    assert_eq!(page.parent, Some(SettingsPage::Privacy));
    assert!(page.blurb.is_none());
    assert_eq!(
        settings_path(SettingsPage::WhatsSent),
        [SettingsPage::Privacy, SettingsPage::WhatsSent]
    );
    assert!(settings_page(SettingsPage::Wallpaper, ctx).drawn);
}

#[test]
fn the_search_looks_inside_choices_and_shows_the_real_row() {
    let mut ctx = context("en");
    let groups = settings_search("duckduckgo", ctx.clone());
    let found = &groups[0].results[0];
    assert_eq!(groups[0].title, "Search");
    assert_eq!(found.row, row(SettingsPage::Search, "engine", &ctx));
    assert_eq!(found.option.as_deref(), Some("DuckDuckGo"));

    let dark = &settings_search("dark", ctx.clone())[0];
    assert_eq!(dark.results[0].row.id, "theme");
    let RowKind::Choices { preview, .. } = dark.results[0].row.kind else {
        panic!("the theme is a choice");
    };
    assert_eq!(preview, ChoicePreview::Theme);

    let sent = settings_search("crash reports", ctx.clone());
    assert_eq!(sent[0].title, "Privacy › What’s sent");
    let about = settings_search("ABOUT", ctx.clone());
    assert_eq!(about[0].results[0].row.id, "page.about");
    assert!(settings_search("  ", ctx.clone()).is_empty());
    assert!(settings_search("zzzz", ctx.clone()).is_empty());

    ctx.locale = "es".into();
    let plain = settings_search("contrasenas", ctx.clone());
    assert_eq!(plain[0].results[0].row.id, "page.passwords");
}

#[test]
fn the_search_finds_tabs_open_on_other_devices() {
    let mut ctx = context("en");
    ctx.active_space_id = "work".into();
    ctx.sync.status = bay_core::sync::service::SyncStatus::Offline;
    ctx.sync.remote_tabs[0].last_seen_ms = ctx.now - 120_000;
    let groups = settings_search("bay.example", ctx.clone());
    let device = groups.iter().find(|group| group.id == "device.mac");
    let device = device.expect("the computer's tabs");
    assert_eq!(device.title, "Tabs on MacBook");
    assert!(device.pages.is_empty());
    assert!(matches!(
        &device.results[0].row.kind,
        RowKind::Action { action: SettingsAction::OpenSyncedTab { space_id, device_id, url } }
            if space_id == "work" && device_id == "mac" && url == "https://bay.example/"
    ));
    assert!(
        device.results[0]
            .row
            .detail
            .as_deref()
            .unwrap()
            .contains("Offline · Synced 2 min ago")
    );
    ctx.sync.types.tabs = false;
    assert!(
        settings_search("bay.example", ctx)
            .iter()
            .all(|group| group.id != "device.mac")
    );
}

#[test]
fn a_custom_engine_is_used_only_when_its_address_can_be() {
    assert!(custom_engine_action("https://find.example/?q=").is_none());
    assert!(custom_engine_action("http://find.example/?q=%s").is_none());
    let action = custom_engine_action(" https://find.example/?q=%s ");
    let url = "https://find.example/?q=%s".to_owned();
    assert_eq!(
        action,
        Some(SettingsAction::UseCustomEngine { url: url.clone() })
    );

    let mut ctx = context("en");
    ctx.prefs.search_engine_id = "custom".into();
    ctx.prefs.custom_search_url = Some(url.clone());
    let engine = row(SettingsPage::Search, "engine", &ctx);
    assert_eq!(engine.value.as_deref(), Some("Custom"));
    let RowKind::Choices { custom, .. } = engine.kind else {
        panic!("the engine is a choice");
    };
    let custom = custom.unwrap();
    assert!(custom.selected);
    assert_eq!(custom.text, url);
}

/// Everything a row can do, with what it asks first.
fn deeds(row: &SettingsRow) -> Vec<(SettingsAction, Option<SettingsConfirm>)> {
    match &row.kind {
        RowKind::Action { action } => vec![(action.clone(), row.confirm.clone())],
        RowKind::Sheet { actions } => actions
            .iter()
            .map(|each| (each.action.clone(), each.confirm.clone()))
            .collect(),
        RowKind::Toggle {
            when_on, when_off, ..
        } => vec![(when_on.clone(), None), (when_off.clone(), None)],
        _ => Vec::new(),
    }
}

/// Rows whose action can't be taken back ask first, in words of their own.
#[test]
fn rows_that_lose_something_ask_first() {
    for mut ctx in every_context() {
        for kind in ClearKind::EVERY {
            ctx.clear = ClearChoice {
                range: ClearRange::Day,
                kinds: vec![kind],
            };
            for page in SETTINGS_PAGES {
                for row in rows(page, &ctx) {
                    for (action, confirm) in deeds(&row) {
                        let loses = match &action {
                            SettingsAction::Clear { choice } => {
                                choice.kinds.iter().any(|kind| kind.is_missed())
                            }
                            SettingsAction::ForgetLogin { .. } | SettingsAction::LeaveSync => true,
                            _ => false,
                        };
                        assert_eq!(confirm.is_some(), loses, "{page:?}: {}", row.id);
                        if let Some(confirm) = confirm {
                            assert!(!confirm.detail.contains('{'), "{}", confirm.detail);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_saved_sign_in_can_be_copied_and_deleted() {
    let ctx = every_context()
        .into_iter()
        .find(|ctx| ctx.logins.as_ref().is_some_and(|logins| !logins.is_empty()))
        .unwrap();
    let RowKind::Sheet { actions } = &rows(SettingsPage::Passwords, &ctx)[0].kind else {
        panic!("a sign-in opens a sheet");
    };
    assert!(matches!(
        actions.last().unwrap().action,
        SettingsAction::ForgetLogin { .. }
    ));
    assert!(
        actions
            .iter()
            .any(|each| matches!(each.action, SettingsAction::CopyPassword { .. }))
    );
}

#[test]
fn clearing_says_what_goes_and_what_the_range_cant_hold() {
    let mut ctx = context("en");
    ctx.engine_clears = EngineClears {
        ranged: true,
        cache_alone: true,
    };
    let clear = |ctx: &SettingsContext| row(SettingsPage::ClearData, "clear", ctx);
    let detail =
        |ctx: &SettingsContext, id: &str| row(SettingsPage::ClearData, id, ctx).detail.unwrap();
    let words = catalog("en".into());
    let whole = &words["clear.whole"];

    let on: Vec<_> = rows(SettingsPage::ClearData, &ctx)
        .into_iter()
        .filter(|row| matches!(row.kind, RowKind::Toggle { on: true, .. }))
        .map(|row| row.id)
        .collect();
    assert_eq!(
        on,
        [
            "clear.history",
            "clear.downloads",
            "clear.archive",
            "clear.cache"
        ]
    );
    assert!(clear(&ctx).confirm.is_none());
    assert!(!detail(&ctx, "clear.cookies").contains(whole.as_str()));
    assert!(detail(&ctx, "clear.pins").contains(whole.as_str()));

    ctx.clear.kinds = vec![ClearKind::Cookies];
    assert_eq!(clear(&ctx).label, "Clear cookies and site data");
    assert!(clear(&ctx).confirm.is_some());
    ctx.clear.kinds.clear();
    assert!(clear(&ctx).disabled);

    // An engine that can only clear everything, cookies and cached files together.
    ctx.engine_clears = EngineClears::default();
    ctx.clear.kinds = vec![ClearKind::Cache, ClearKind::Cookies];
    let ids: Vec<_> = rows(SettingsPage::ClearData, &ctx)
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert!(!ids.contains(&"clear.cache".to_owned()));
    assert!(detail(&ctx, "clear.cookies").contains(whole.as_str()));
    ctx.clear.range = ClearRange::All;
    assert!(!detail(&ctx, "clear.cookies").contains(whole.as_str()));
}

#[test]
fn a_row_reports_on_its_own_work() {
    let mut ctx = context("en");
    let report = |row: &str, status, detail: Option<&str>| RowReport {
        row: row.into(),
        status,
        detail: detail.map(str::to_owned),
    };
    ctx.reports = vec![
        report("clear", RowStatus::Busy, None),
        report(
            "importPreferences",
            RowStatus::Failed,
            Some("Not a file from Bay."),
        ),
        report("exportPreferences", RowStatus::Done, None),
    ];
    let clear = row(SettingsPage::ClearData, "clear", &ctx);
    assert_eq!(clear.status, Some(RowStatus::Busy));
    assert!(clear.disabled);
    let failed = row(SettingsPage::General, "importPreferences", &ctx);
    assert_eq!(failed.value.as_deref(), Some("Try again"));
    assert_eq!(failed.detail.as_deref(), Some("Not a file from Bay."));
    assert!(!failed.disabled);
    let done = row(SettingsPage::General, "exportPreferences", &ctx);
    assert_eq!(done.status, Some(RowStatus::Done));
}
