//! Between the store and the platform. The store (bay-state) says what should be: which windows, which tabs, which
//! pages. This crate works out what the platform must do to match it, as plans of plain operations the app runs
//! (macOS's windows and NNCore's page views in bay-app), and turns the platform's reports (a page navigated, a
//! window moved or closed) into store commands. Everything is synchronous and deterministic, so the tests run it
//! against the store alone (decision D12).
//!
//! The React Native app's counterparts: lib/nativeWindows.ts and lib/shellService.ts (windows),
//! components/window/TabPageCard.tsx and lib/tabNavigation.ts (pages), lib/persist.ts (saving).

pub mod ask_page;
pub mod bar_actions;
pub mod bookmark_dialog;
pub mod bookmark_move;
pub mod bookmark_sync;
pub mod bookmarks_page;
pub mod boosts;
pub mod boosts_doc;
pub mod capture;
pub mod cli;
pub mod command_bar;
pub mod desktop_shortcuts;
pub mod downloads;
pub mod easel;
pub mod engine_requests;
pub mod extensions;
pub mod history;
pub mod history_page;
pub mod icon_cache;
pub mod import_apply;
pub mod import_flow;
pub mod kill_switches;
pub mod layout;
pub mod library;
pub mod lifecycle;
pub mod links_pane;
pub mod little_bay;
pub mod live_doc;
pub mod local_files;
pub mod mac_integration;
pub mod media;
pub mod meeting_groups;
pub mod meetings;
pub mod menu_lists;
pub mod motion;
pub mod new_tab;
pub mod new_tab_cards;
pub mod notifications;
pub mod onboarding;
pub mod open;
pub mod overlay_motion;
pub mod page_engines;
pub mod pages;
pub mod palette_menu;
pub mod palette_start;
pub mod peek_motion;
pub mod plugin_host;
pub mod plugins_pane;
pub mod profile_cleanup;
pub mod prompts;
pub mod saver;
pub mod settings_nav;
pub mod settings_panes;
pub mod sharing;
pub mod shortcuts;
pub mod sidebar;
pub mod sidebar_drag;
pub mod sidebar_export;
pub mod sidebar_motion;
pub mod sidebar_overflow;
pub mod sidebar_rows;
pub mod sidebar_tiles;
pub mod site;
pub mod site_icons;
pub mod site_previews;
pub mod space_icons;
pub mod space_switcher;
pub mod symbol_colors;
pub mod tab_icon;
pub mod tab_strip;
pub mod theme_controls;
pub mod tidy;
pub mod tidy_tabs;
pub mod toolbar_auto_hide;
pub mod toolbar_hold;
pub mod translate;
pub mod unread;
pub mod updates;
pub mod windows;

pub use pages::{Change, PageEvent, PageFacts, PageOp, PageSpec, Pages};
pub use saver::Saver;
pub use windows::{WindowOp, WindowSpec, Windows};

pub mod telemetry;
pub mod window_questions;

pub mod chrome_tabs;
