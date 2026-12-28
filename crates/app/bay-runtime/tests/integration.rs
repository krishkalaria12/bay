mod integration {
    mod bookmark_dialog;
    mod bookmark_sync;
    mod bookmarks_page;
    mod bug_properties;
    mod chromium_adoption;
    mod downloads;
    mod history;
    mod history_page;
    mod import_apply;
    mod interaction_properties;
    mod library;
    mod lifecycle;
    mod mac_integration;
    mod menu_lists;
    mod onboarding;
    mod open;
    mod page_engines;
    mod pages;
    mod settings_nav;
    mod sidebar;
    mod sidebar_rows;
    mod tab_strip;
    mod tidy;
    mod tidy_tabs;
    mod translate;
    mod window_per_space;
    mod windows;

    use std::cell::Cell;

    use bay_state::Browser;
    use bay_state::store::{Clock, resolve_typed};

    /// A browser whose clock stands still.
    fn browser() -> Browser {
        Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(1_764_000_000_000.0)))
    }
}
