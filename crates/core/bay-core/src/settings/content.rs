//! What each page of Settings says: its name, its line, the words it's found by, its tile on the index, and its sections
//! of rows.

use super::rows::{Choices, act, change, opens, option, says, section, sheet_action, tag, toggle};
use super::{
    ChoicePreview, CustomChoice, DefaultBrowser, LoginSummary, RowKind, SettingsAction,
    SettingsConfirm, SettingsContext, SettingsOption, SettingsPage, SettingsPlatform, SettingsRow,
    SettingsSection, SettingsTile, SheetAction, Words, clear, rows, sync,
};
use crate::i18n::locale_name;
use crate::js::number_string;
use crate::store::model::{
    PreferencesUpdate, START_PAGE_HOURS, TEXT_SIZE_MAX, TEXT_SIZE_MIN, TEXT_SIZE_STEP,
};
use crate::store::{
    AppLinks, BrowserPreferences, StartPageParts, SwipeMode, ThemeChoice, YouTubeCleanup,
};
use crate::sync::service::SyncStatus;

/// The colours of the index's tiles, white glyphs on them, one per kind of page (as iOS Settings has them).
mod tint {
    pub const GREY: &str = "#8E8E93";
    pub const BLUE: &str = "#3478F6";
    pub const PINK: &str = "#D9488F";
    pub const ORANGE: &str = "#F08C2E";
    pub const INDIGO: &str = "#5E5CE6";
    pub const AMBER: &str = "#F29A1F";
    pub const PURPLE: &str = "#8B5CF6";
    pub const GREEN: &str = "#34A853";
}

/// The custom search engine's id: its address is typed inside the engines' sheet.
pub const CUSTOM_ENGINE_ID: &str = "custom";

pub const SOURCE_URL: &str = "https://github.com/krishkalaria12/bay";
pub const ISSUES_URL: &str = "https://github.com/krishkalaria12/bay/issues";

/// An index page's words for the search besides its name, and its tile.
struct Entry {
    keywords: &'static [&'static str],
    icon: &'static str,
    tint: Option<&'static str>,
}

const fn entry(
    keywords: &'static [&'static str],
    icon: &'static str,
    tint: Option<&'static str>,
) -> Entry {
    Entry {
        keywords,
        icon,
        tint,
    }
}

/// None for a page a row opens.
fn index_entry(page: SettingsPage) -> Option<Entry> {
    use SettingsPage as P;
    Some(match page {
        P::Sync => entry(&["settings.keywords.sync"], "sync", Some(tint::GREEN)),
        P::General => entry(
            &["settings.keywords.general", "settings.keywords.import"],
            "settings",
            Some(tint::GREY),
        ),
        P::Appearance => entry(
            &["settings.keywords.appearance"],
            "palette",
            Some(tint::PINK),
        ),
        P::Tabs => entry(&["settings.keywords.tabs"], "tabs", Some(tint::ORANGE)),
        P::Search => entry(&["settings.keywords.search"], "search", Some(tint::BLUE)),
        P::Websites => entry(
            &["settings.keywords.websites", "settings.keywords.youtube"],
            "globe",
            Some(tint::PURPLE),
        ),
        P::Privacy => entry(&["settings.keywords.privacy"], "lock", Some(tint::INDIGO)),
        P::Passwords => entry(&["settings.keywords.passwords"], "key", Some(tint::AMBER)),
        P::About => entry(
            &["settings.keywords.about", "settings.keywords.report"],
            "mark",
            None,
        ),
        _ => return None,
    })
}

/// The words an index page is known by, besides its name.
pub(super) fn keywords(page: SettingsPage, words: &Words) -> String {
    let entry = index_entry(page);
    let keys = entry.map(|entry| entry.keywords).unwrap_or_default();
    let texts: Vec<String> = keys.iter().map(|key| words.t(key)).collect();
    texts.join(" ")
}

/// A page's tile on the index and in its header: a glyph on a colour.
pub(super) fn page_tile(page: SettingsPage) -> Option<SettingsTile> {
    index_entry(page).map(|entry| SettingsTile {
        icon: entry.icon.into(),
        tint: entry.tint.map(Into::into),
    })
}

/// A page's name, as its row, its header and the search's paths say it.
pub(super) fn page_title(page: SettingsPage) -> &'static str {
    use SettingsPage as P;
    match page {
        P::Sync => "settings.page.sync",
        P::General => "settings.page.general",
        P::Appearance => "settings.appearance",
        P::Tabs => "settings.page.tabs",
        P::Search => "settings.page.search",
        P::Websites => "settings.page.websites",
        P::Privacy => "settings.privacy",
        P::Passwords => "settings.page.passwords",
        P::About => "settings.about",
        P::SyncJoin => "settings.page.syncJoin",
        P::SyncPhrase => "settings.page.syncPhrase",
        P::Wallpaper => "settings.wallpaper",
        P::AppIcon => "settings.group.appIcon",
        P::SiteShortcuts => "siteSearch.title",
        P::WhatsSent => "settings.telemetry.sent",
        P::ClearData => "settings.clearData",
        P::Credits => "settings.group.licences",
    }
}

/// A page's one line under its name; the pages a row opens have none.
pub(super) fn page_blurb(page: SettingsPage) -> Option<&'static str> {
    use SettingsPage as P;
    Some(match page {
        P::Sync => "settings.blurb.sync",
        P::General => "settings.blurb.general",
        P::Appearance => "settings.blurb.appearance",
        P::Tabs => "settings.blurb.tabs",
        P::Search => "settings.blurb.search",
        P::Websites => "settings.blurb.websites",
        P::Privacy => "settings.blurb.privacy",
        P::Passwords => "settings.blurb.passwords",
        P::About => "settings.blurb.about",
        _ => return None,
    })
}

struct ArchiveOption {
    days: Option<f64>,
    label: &'static str,
}

const ARCHIVE_OPTIONS: [ArchiveOption; 5] = [
    ArchiveOption {
        days: Some(0.5),
        label: "settings.archive.halfDay",
    },
    ArchiveOption {
        days: Some(1.0),
        label: "settings.archive.oneDay",
    },
    ArchiveOption {
        days: Some(7.0),
        label: "settings.archive.week",
    },
    ArchiveOption {
        days: Some(30.0),
        label: "settings.archive.month",
    },
    ArchiveOption {
        days: None,
        label: "settings.archive.never",
    },
];

const THEMES: [(ThemeChoice, &str); 3] = [
    (ThemeChoice::System, "settings.theme.system"),
    (ThemeChoice::Light, "settings.theme.light"),
    (ThemeChoice::Dark, "settings.theme.dark"),
];

const SWIPE_MODES: [(SwipeMode, &str); 3] = [
    (SwipeMode::Anywhere, "settings.swipe.anywhere"),
    (SwipeMode::Edges, "settings.swipe.edges"),
    (SwipeMode::Off, "settings.swipe.off"),
];

const APP_LINKS: [(AppLinks, &str); 2] = [
    (AppLinks::App, "settings.appLinks.app"),
    (AppLinks::Browser, "settings.appLinks.browser"),
];

struct Credit {
    name: &'static str,
    licence: &'static str,
    url: &'static str,
    android: bool,
}

const fn credit(name: &'static str, licence: &'static str, url: &'static str) -> Credit {
    Credit {
        name,
        licence,
        url,
        android: false,
    }
}

const fn android_credit(name: &'static str, licence: &'static str, url: &'static str) -> Credit {
    Credit {
        name,
        licence,
        url,
        android: true,
    }
}

/// The software Bay is built from, and the licence each ships under. Names and licences stay as their projects write them.
const CREDITS: [Credit; 16] = [
    credit("Bay", "Apache-2.0", SOURCE_URL),
    credit(
        "Cra",
        "MIT · © 2026 Victor Kildahl",
        "https://github.com/VictorKildahl/cra",
    ),
    credit(
        "Yab",
        "Apache-2.0 · © 2026 Serafim Korablev",
        "https://github.com/yetanotherbrowser/yab",
    ),
    android_credit("Chromium", "BSD-3-Clause", "https://www.chromium.org/"),
    credit(
        "adblock-rust",
        "MPL-2.0",
        "https://github.com/brave/adblock-rust",
    ),
    credit(
        "uBlock Origin",
        "GPL-3.0",
        "https://github.com/gorhill/uBlock",
    ),
    credit(
        "brave/adblock-resources",
        "MPL-2.0",
        "https://github.com/brave/adblock-resources",
    ),
    credit(
        "EasyList, EasyPrivacy",
        "GPL-3.0 / CC BY-SA 3.0",
        "https://easylist.to/",
    ),
    credit(
        "Peter Lowe's list",
        "pgl.yoyo.org",
        "https://pgl.yoyo.org/adservers/",
    ),
    android_credit(
        "Material Symbols",
        "Apache-2.0",
        "https://github.com/google/material-design-icons",
    ),
    credit("Inter", "OFL-1.1", "https://github.com/rsms/inter"),
    credit("Caveat", "OFL-1.1", "https://github.com/googlefonts/caveat"),
    credit(
        "Literata",
        "OFL-1.1",
        "https://github.com/googlefonts/literata",
    ),
    credit("Nunito", "OFL-1.1", "https://github.com/googlefonts/nunito"),
    credit("Charis SIL", "OFL-1.1", "https://software.sil.org/charis/"),
    credit(
        "Lora",
        "OFL-1.1",
        "https://github.com/cyrealtype/Lora-Cyrillic",
    ),
];

/// What the index says at the right of a page's row: the setting it is on.
pub(super) fn index_value(
    page: SettingsPage,
    ctx: &SettingsContext,
    words: &Words,
) -> Option<String> {
    let prefs = &ctx.prefs;
    match page {
        SettingsPage::Sync => Some(match ctx.sync.status {
            SyncStatus::Off => words.t("pin.off"),
            status => sync::status_text(status, words),
        }),
        SettingsPage::Appearance => THEMES
            .iter()
            .find(|(theme, _)| *theme == prefs.theme)
            .map(|(_, label)| words.t(label)),
        SettingsPage::Search => engine_name(ctx, words),
        SettingsPage::Privacy => match prefs.blocking_paused_hosts.len() {
            0 => prefs
                .block_content
                .then(|| words.t("settings.blockContent")),
            paused => Some(words.with("settings.paused.count", &[("count", paused.to_string())])),
        },
        SettingsPage::Websites => (prefs.text_size != BrowserPreferences::default().text_size)
            .then(|| words.with("format.percent", &[("value", prefs.text_size.to_string())])),
        SettingsPage::Passwords => ctx
            .logins
            .as_ref()
            .filter(|logins| !logins.is_empty())
            .map(|logins| logins.len().to_string()),
        SettingsPage::About => Some(ctx.version.clone()),
        _ => None,
    }
}

fn engine_name(ctx: &SettingsContext, words: &Words) -> Option<String> {
    if ctx.prefs.search_engine_id == CUSTOM_ENGINE_ID {
        return Some(words.t("settings.customEngine"));
    }
    ctx.engines
        .iter()
        .find(|engine| engine.id == ctx.prefs.search_engine_id)
        .map(|engine| engine.name.clone())
}

/// A page's sections, top to bottom.
pub(super) fn sections(
    page: SettingsPage,
    ctx: &SettingsContext,
    words: &Words,
) -> Vec<SettingsSection> {
    use SettingsPage as P;
    let mut sections = match page {
        P::Sync => sync::sections(ctx, words),
        P::General => general(ctx, words),
        P::Appearance => appearance(ctx, words),
        P::Tabs => tabs(ctx, words),
        P::Search => search(ctx, words),
        P::Websites => websites(ctx, words),
        P::Privacy => privacy(ctx, words),
        P::Passwords => passwords(ctx, words),
        P::About => about(ctx, words),
        P::WhatsSent => whats_sent(ctx, words),
        P::ClearData => clear::sections(ctx, words),
        P::Credits => credits(ctx, words),
        P::SyncJoin | P::SyncPhrase | P::Wallpaper | P::AppIcon | P::SiteShortcuts => Vec::new(),
    };
    for row in sections.iter_mut().flat_map(|section| &mut section.rows) {
        if let Some(report) = ctx.reports.iter().find(|report| report.row == row.id) {
            report.show(row, words);
        }
    }
    sections
}

fn general(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let prefs = &ctx.prefs;
    let (is_default, how) = match (ctx.default_browser, ctx.platform) {
        (DefaultBrowser::Default, _) => {
            (Some("settings.default.yes"), "settings.default.isDefault")
        }
        (state, platform) => (
            (state == DefaultBrowser::Not).then_some("settings.default.no"),
            match platform {
                SettingsPlatform::Ios => "settings.default.howIos",
                SettingsPlatform::Android => "settings.default.howAndroid",
            },
        ),
    };

    let mut languages = vec![follow_phone(ctx, words)];
    languages.extend(crate::i18n::LOCALE_IDS.iter().map(|locale| {
        option(
            *locale,
            format!("settings-language-{locale}"),
            locale_name(locale).to_owned(),
            ctx.language.saved.as_deref() == Some(*locale),
            SettingsAction::SetLanguage {
                locale: Some((*locale).to_owned()),
            },
        )
    }));
    let swipes = SWIPE_MODES
        .iter()
        .map(|(mode, label)| {
            let id = tag(mode);
            option(
                id.clone(),
                format!("settings-swipe-{id}"),
                t(label),
                prefs.swipe_to_navigate == *mode,
                change(PreferencesUpdate {
                    swipe_to_navigate: Some(*mode),
                    ..Default::default()
                }),
            )
        })
        .collect();
    let app_links = APP_LINKS
        .iter()
        .map(|(links, label)| {
            let id = tag(links);
            option(
                id.clone(),
                format!("settings-app-links-{id}"),
                t(label),
                prefs.app_links == *links,
                change(PreferencesUpdate {
                    app_links: Some(*links),
                    ..Default::default()
                }),
            )
        })
        .collect();

    vec![
        section(
            "phone",
            vec![
                act(
                    "defaultBrowser",
                    "settings-default-browser",
                    "home",
                    t("settings.defaultBrowser"),
                    SettingsAction::MakeDefault,
                )
                .value(is_default.map(t))
                .detail(Some(t(how))),
                Choices::of(languages, None).row(
                    "language",
                    "settings-language",
                    "translate",
                    t("settings.language"),
                ),
            ],
        )
        .title(t("sync.thisPhone")),
        section(
            "moving",
            vec![
                Choices::of(swipes, Some(t("settings.swipe.note"))).row(
                    "swipe",
                    "settings-swipe",
                    "swipe",
                    t("settings.swipe"),
                ),
                toggle(
                    "pullToRefresh",
                    "settings-pull-refresh",
                    "reload",
                    t("settings.pullToRefresh"),
                    prefs.pull_to_refresh,
                    |on| {
                        change(PreferencesUpdate {
                            pull_to_refresh: Some(on),
                            ..Default::default()
                        })
                    },
                ),
                Choices::of(app_links, Some(t("settings.appLinks.note"))).row(
                    "appLinks",
                    "settings-app-links",
                    "link",
                    t("settings.appLinks"),
                ),
            ],
        )
        .title(t("settings.group.moving")),
        section(
            "things",
            vec![
                act(
                    "import",
                    "settings-import",
                    "import",
                    t("settings.import"),
                    SettingsAction::Import,
                ),
                act(
                    "importPreferences",
                    "preferences-import",
                    "download",
                    t("preferences.import"),
                    SettingsAction::ImportPreferences,
                ),
                act(
                    "exportPreferences",
                    "preferences-export",
                    "share",
                    t("preferences.export"),
                    SettingsAction::ExportPreferences,
                ),
            ],
        )
        .title(t("settings.group.things")),
    ]
}

/// The language choice that follows the phone, naming the language that is now.
fn follow_phone(ctx: &SettingsContext, words: &Words) -> SettingsOption {
    let mut follow = option(
        "system",
        "settings-language-system",
        words.t("settings.language.system"),
        ctx.language.saved.is_none(),
        SettingsAction::SetLanguage { locale: None },
    );
    follow.detail = Some(words.with(
        "settings.language.systemDetail",
        &[("language", locale_name(&ctx.language.device).to_owned())],
    ));
    follow
}

fn appearance(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let themes = THEMES
        .iter()
        .map(|(theme, label)| {
            let id = tag(theme);
            option(
                id.clone(),
                format!("settings-theme-{id}"),
                t(label),
                ctx.prefs.theme == *theme,
                change(PreferencesUpdate {
                    theme: Some(*theme),
                    ..Default::default()
                }),
            )
        })
        .collect();
    let mut look = vec![
        opens(
            "wallpaper",
            "settings-wallpaper",
            "wallpaper",
            t("settings.wallpaper"),
            SettingsPage::Wallpaper,
        )
        .value(Some(ctx.wallpaper_name.clone())),
    ];
    if let Some(icon) = &ctx.app_icon_name {
        look.push(
            opens(
                "appIcon",
                "settings-app-icon",
                "mark",
                t("settings.group.appIcon"),
                SettingsPage::AppIcon,
            )
            .value(Some(icon.clone())),
        );
    }
    vec![
        section(
            "theme",
            vec![Choices::of(themes, None).preview(ChoicePreview::Theme).row(
                "theme",
                "settings-theme",
                "contrast",
                t("settings.group.theme"),
            )],
        )
        .title(t("settings.group.theme"))
        .footer(t("settings.appearance.note")),
        section("look", look),
    ]
}

fn tabs(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let prefs = &ctx.prefs;
    let hours = START_PAGE_HOURS
        .iter()
        .map(|hours| {
            let id = hours.map_or_else(|| "never".to_owned(), |hours| hours.to_string());
            option(
                id.clone(),
                format!("settings-start-page-{id}"),
                match hours {
                    None => t("settings.startPage.never"),
                    Some(1) => t("settings.startPage.oneHour"),
                    Some(hours) => {
                        words.with("settings.startPage.hours", &[("hours", hours.to_string())])
                    }
                },
                prefs.start_page_after_hours == *hours,
                change(PreferencesUpdate {
                    start_page_after_hours: Some((*hours).into()),
                    ..Default::default()
                }),
            )
        })
        .collect();
    let archive = ARCHIVE_OPTIONS
        .iter()
        .map(|choice| {
            let id = choice
                .days
                .map_or_else(|| "never".to_owned(), number_string);
            option(
                id.clone(),
                format!("settings-archive-{id}"),
                t(choice.label),
                prefs.archive_after_days == choice.days,
                SettingsAction::SetArchiveAfterDays { days: choice.days },
            )
        })
        .collect();

    let export = match ctx.open_tab_count {
        1 => t("settings.exportTabs.one"),
        count => words.with("settings.exportTabs.count", &[("count", count.to_string())]),
    };
    vec![
        section(
            "opening",
            vec![
                toggle(
                    "openSearchOnLaunch",
                    "settings-search-on-launch",
                    "keyboard",
                    t("settings.searchOnLaunch"),
                    prefs.open_search_on_launch,
                    |on| {
                        change(PreferencesUpdate {
                            open_search_on_launch: Some(on),
                            ..Default::default()
                        })
                    },
                )
                .detail(Some(t("settings.searchOnLaunch.detail"))),
                Choices::of(hours, Some(t("settings.startPage.note"))).row(
                    "startPage",
                    "settings-start-page",
                    "history",
                    t("settings.startPageAfter"),
                ),
            ],
        )
        .title(t("settings.group.opening")),
        section("startPage", start_page_parts(ctx, words)).title(t("settings.group.startShows")),
        section(
            "tabs",
            vec![
                Choices::of(archive, Some(t("settings.archive.note"))).row(
                    "archive",
                    "settings-archive",
                    "archive",
                    t("settings.archiveInactive"),
                ),
                act(
                    "export",
                    "settings-export-tabs",
                    "share",
                    t("settings.exportTabs"),
                    SettingsAction::ExportTabs,
                )
                .detail((ctx.open_tab_count > 0).then_some(export))
                .disabled(ctx.open_tab_count == 0),
            ],
        )
        .title(t("settings.group.tabs")),
    ]
}

/// What the start page shows, one switch a part. Its own Customize sheet draws the same rows.
pub(super) fn start_page_parts(ctx: &SettingsContext, words: &Words) -> Vec<SettingsRow> {
    let t = |key: &str| words.t(key);
    let parts = ctx.prefs.start_page;
    let part = |id: &str, icon, label, on, with: fn(StartPageParts, bool) -> StartPageParts| {
        toggle(
            &format!("start.{id}"),
            &format!("settings-start-{id}"),
            icon,
            label,
            on,
            |on| {
                change(PreferencesUpdate {
                    start_page: Some(with(parts, on)),
                    ..Default::default()
                })
            },
        )
    };
    vec![
        part(
            "essentials",
            "pin",
            t("settings.start.essentials"),
            parts.essentials,
            |parts, essentials| StartPageParts {
                essentials,
                ..parts
            },
        ),
        part(
            "recent",
            "history",
            t("settings.start.recent"),
            parts.recent,
            |parts, recent| StartPageParts { recent, ..parts },
        ),
        part(
            "bookmarks",
            "bookmark",
            t("settings.bookmarks"),
            parts.bookmarks,
            |parts, bookmarks| StartPageParts { bookmarks, ..parts },
        ),
        part(
            "devices",
            "laptop",
            t("settings.start.devices"),
            parts.devices,
            |parts, devices| StartPageParts { devices, ..parts },
        )
        .detail(Some(t("settings.start.devicesDetail"))),
    ]
}

fn search(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let prefs = &ctx.prefs;
    let engine = engine_name(ctx, words).unwrap_or_default();
    let engines = ctx
        .engines
        .iter()
        .map(|engine| {
            option(
                engine.id.clone(),
                format!("settings-engine-{}", engine.id),
                engine.name.clone(),
                engine.id == prefs.search_engine_id,
                SettingsAction::ChooseEngine {
                    id: engine.id.clone(),
                },
            )
        })
        .collect();
    let custom = CustomChoice {
        test_id: "settings-engine-custom".into(),
        label: t("settings.customEngine"),
        detail: t("settings.customEngine.detail"),
        text: prefs.custom_search_url.clone().unwrap_or_default(),
        note: t("settings.customEngine.note"),
        action: t("settings.customEngine.use"),
        selected: prefs.search_engine_id == CUSTOM_ENGINE_ID,
    };
    let sees = if !prefs.search_suggestions {
        t("settings.searchSuggestions.off")
    } else if engine.is_empty() {
        t("settings.searchSuggestions.default")
    } else {
        words.with(
            "settings.searchSuggestions.on",
            &[("engine", engine.clone())],
        )
    };
    let note = words.with("settings.search.engineNote", &[("engine", engine)]);
    vec![section(
        "search",
        vec![
            Choices::of(engines, Some(note)).custom(custom).row(
                "engine",
                "settings-engine",
                "search",
                t("settings.searchEngine"),
            ),
            toggle(
                "suggestions",
                "settings-suggestions",
                "outline",
                t("settings.searchSuggestions"),
                prefs.search_suggestions,
                |on| {
                    change(PreferencesUpdate {
                        search_suggestions: Some(on),
                        ..Default::default()
                    })
                },
            )
            .detail(Some(sees)),
            opens(
                "siteShortcuts",
                "settings-site-shortcuts",
                "globe",
                t("siteSearch.title"),
                SettingsPage::SiteShortcuts,
            ),
        ],
    )]
}

fn websites(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let prefs = &ctx.prefs;
    let zooms = (TEXT_SIZE_MIN..=TEXT_SIZE_MAX)
        .step_by(TEXT_SIZE_STEP as usize)
        .map(|size| {
            option(
                size.to_string(),
                format!("settings-text-size-{size}"),
                words.with("format.percent", &[("value", size.to_string())]),
                prefs.text_size == size,
                change(PreferencesUpdate {
                    text_size: Some(size as f64),
                    ..Default::default()
                }),
            )
        })
        .collect();
    let fonts = crate::browser::SITE_FONTS
        .iter()
        .map(|(font, label)| {
            let id = tag(font);
            option(
                id.clone(),
                format!("settings-site-font-{id}"),
                t(label),
                prefs.site_font == *font,
                change(PreferencesUpdate {
                    site_font: Some(*font),
                    ..Default::default()
                }),
            )
        })
        .collect();
    let hides = |id: &str, label, on, with: fn(YouTubeCleanup, bool) -> YouTubeCleanup| {
        toggle(id, &format!("settings-yt-{id}"), "hide", label, on, |on| {
            change(PreferencesUpdate {
                youtube: Some(with(prefs.youtube, on)),
                ..Default::default()
            })
        })
    };
    let youtube = prefs.youtube;
    vec![
        section(
            "reading",
            vec![
                Choices::of(zooms, Some(t("settings.zoom.previewBody")))
                    .preview(ChoicePreview::Zoom)
                    .row(
                        "textSize",
                        "settings-text-size",
                        "textSize",
                        t("settings.pageZoom"),
                    ),
                Choices::of(fonts, Some(t("settings.siteFont.note")))
                    .preview(ChoicePreview::Font)
                    .row(
                        "siteFont",
                        "settings-site-font",
                        "font",
                        t("settings.siteFont"),
                    ),
            ],
        )
        .title(t("settings.group.reading")),
        section(
            "youtube",
            vec![
                hides(
                    "shorts",
                    t("settings.youtube.shorts"),
                    youtube.shorts,
                    |youtube, shorts| YouTubeCleanup { shorts, ..youtube },
                ),
                hides(
                    "suggestions",
                    t("settings.youtube.suggestions"),
                    youtube.suggestions,
                    |youtube, suggestions| YouTubeCleanup {
                        suggestions,
                        ..youtube
                    },
                )
                .detail(Some(t("settings.youtube.suggestionsDetail"))),
                hides(
                    "distractions",
                    t("settings.youtube.distractions"),
                    youtube.distractions,
                    |youtube, distractions| YouTubeCleanup {
                        distractions,
                        ..youtube
                    },
                )
                .detail(Some(t("settings.youtube.distractionsDetail"))),
            ],
        )
        .title(t("settings.group.youtube"))
        .footer(t("settings.youtube.note")),
    ]
}

fn privacy(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let prefs = &ctx.prefs;
    let mut result = vec![
        section(
            "blocking",
            vec![
                toggle(
                    "blockContent",
                    "settings-block-content",
                    "shield",
                    t("settings.blockContent"),
                    prefs.block_content,
                    |on| SettingsAction::SetBlockContent { on },
                ),
                toggle(
                    "skipAmp",
                    "settings-skip-amp",
                    "link",
                    t("settings.skipAmp"),
                    prefs.skip_amp,
                    |on| {
                        change(PreferencesUpdate {
                            skip_amp: Some(on),
                            ..Default::default()
                        })
                    },
                )
                .detail(Some(t("settings.skipAmp.detail"))),
            ],
        )
        .title(t("settings.group.blocking"))
        .footer(ctx.blocker_detail.clone())
        .footer_test_id("settings-block-content-detail"),
    ];

    if !prefs.blocking_paused_hosts.is_empty() {
        let paused = prefs
            .blocking_paused_hosts
            .iter()
            .map(|host| {
                act(
                    format!("paused.{host}"),
                    format!("settings-paused-{host}"),
                    "pause",
                    host.clone(),
                    SettingsAction::ResumeBlocking { host: host.clone() },
                )
                .value(Some(t("settings.paused.resume")))
            })
            .collect();
        result.push(
            section("paused", paused)
                .title(t("settings.group.paused"))
                .footer(t("settings.paused.note")),
        );
    }

    result.extend([
        section(
            "private",
            vec![
                toggle(
                    "lockPrivate",
                    "settings-lock-private",
                    "private",
                    t("settings.lockPrivate"),
                    prefs.lock_private_tabs,
                    |on| SettingsAction::SetLockPrivateTabs { on },
                )
                .detail(Some(t("settings.lockPrivate.detail"))),
            ],
        )
        .title(t("settings.group.private")),
        section(
            "data",
            vec![
                opens(
                    "whatsSent",
                    "settings-whats-sent",
                    "info",
                    t("settings.telemetry.sent"),
                    SettingsPage::WhatsSent,
                ),
                opens(
                    "clearData",
                    "settings-clear-data",
                    "delete",
                    t("settings.clearData"),
                    SettingsPage::ClearData,
                ),
            ],
        )
        .title(t("settings.group.data")),
    ]);
    result
}

/// The switches, each beside what it sends.
fn whats_sent(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    vec![
        section(
            "telemetry",
            vec![toggle(
                "telemetry",
                "settings-telemetry",
                "info",
                t("settings.telemetry"),
                ctx.telemetry_sharing,
                |on| SettingsAction::SetTelemetry { on },
            )],
        )
        .footer(words.sentences(&[t("settings.telemetry.detail"), t("preferences.disclosure")]))
        .footer_test_id("settings-telemetry-detail"),
        section(
            "dailyCount",
            vec![toggle(
                "dailyCount",
                "settings-daily-count",
                "tick",
                t("settings.dailyCount"),
                ctx.daily_count,
                |on| SettingsAction::SetDailyCount { on },
            )],
        )
        .footer(t("settings.dailyCount.detail")),
    ]
}

/// What a tap on a saved sign-in opens: copying either half, and deleting it.
fn login_actions(login: &LoginSummary, words: &Words) -> Vec<SheetAction> {
    let t = |key: &str| words.t(key);
    let site = host_of(&login.origin);
    let mut actions = Vec::new();
    if !login.username.is_empty() {
        actions.push(sheet_action(
            "login-copy-username",
            "copy",
            t("settings.passwords.copyUsername"),
            SettingsAction::CopyUsername {
                login: login.clone(),
            },
        ));
    }
    actions.push(sheet_action(
        "login-copy-password",
        "key",
        t("settings.passwords.copyPassword"),
        SettingsAction::CopyPassword {
            login: login.clone(),
        },
    ));
    actions.push(SheetAction {
        danger: true,
        confirm: Some(SettingsConfirm {
            id: "forget-login".into(),
            title: t("settings.passwords.confirm"),
            detail: words.with(
                "settings.passwords.confirm.detail",
                &[("username", login.username.clone()), ("site", site)],
            ),
            action: t("settings.passwords.confirm.action"),
            cancel: t("settings.confirm.cancel"),
        }),
        ..sheet_action(
            "login-delete",
            "delete",
            t("settings.passwords.confirm.action"),
            SettingsAction::ForgetLogin {
                login: login.clone(),
            },
        )
    });
    actions
}

fn passwords(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let mut saved: Vec<SettingsRow> = ctx
        .logins
        .iter()
        .flatten()
        .map(|login| {
            rows::row(
                format!("login.{}.{}", login.origin, login.username),
                format!("saved-login-{}-{}", login.origin, login.username),
                "key",
                host_of(&login.origin),
                RowKind::Sheet {
                    actions: login_actions(login, words),
                },
            )
            .detail((!login.username.is_empty()).then(|| login.username.clone()))
        })
        .collect();
    if saved.is_empty() {
        saved.push(says(
            "none",
            "settings-passwords-none",
            "key",
            t("settings.passwords.none"),
        ));
    }
    vec![section("saved", saved).footer(t("settings.passwords.note"))]
}

fn about(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let kept = match ctx.crash_count {
        0 => None,
        1 => Some(t("settings.reportProblem.oneError")),
        count => Some(words.with(
            "settings.reportProblem.errors",
            &[("count", count.to_string())],
        )),
    };
    let report = vec![
        SheetAction {
            detail: Some(t("settings.reportProblem.detail")),
            ..sheet_action(
                "report-share",
                "share",
                t("settings.reportProblem.share"),
                SettingsAction::ShareReport,
            )
        },
        SheetAction {
            detail: Some(t("settings.about.issueDetail")),
            ..sheet_action(
                "report-issue",
                "link",
                t("settings.about.issue"),
                SettingsAction::OpenLink {
                    url: ISSUES_URL.into(),
                },
            )
        },
    ];
    vec![
        section(
            "bay",
            vec![
                says("version", "settings-about-version", "mark", "Bay".into())
                    .value(Some(ctx.version.clone())),
            ],
        )
        .footer(t("settings.about.privacy"))
        .footer_test_id("settings-about-privacy"),
        section(
            "links",
            vec![
                rows::row(
                    "report",
                    "settings-report",
                    "error",
                    t("settings.reportProblem"),
                    RowKind::Sheet { actions: report },
                )
                .value(kept),
                act(
                    "source",
                    "settings-about-source",
                    "inspect",
                    t("settings.about.source"),
                    SettingsAction::OpenLink {
                        url: SOURCE_URL.into(),
                    },
                )
                .detail(Some(host_and_path(SOURCE_URL))),
                act(
                    "showWelcome",
                    "settings-show-welcome",
                    "play",
                    t("settings.showWelcome"),
                    SettingsAction::ShowWelcome,
                )
                .detail(Some(t("settings.showWelcome.note"))),
                opens(
                    "credits",
                    "settings-credits",
                    "outline",
                    t("settings.group.licences"),
                    SettingsPage::Credits,
                ),
            ],
        ),
    ]
}

fn credits(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let rows = CREDITS
        .iter()
        .filter(|credit| !credit.android || ctx.platform == SettingsPlatform::Android)
        .map(|credit| {
            act(
                format!("credit.{}", credit.name),
                format!("settings-credit-{}", credit.name),
                "link",
                credit.name.into(),
                SettingsAction::OpenLink {
                    url: credit.url.into(),
                },
            )
            .detail(Some(credit.licence.into()))
        })
        .collect();
    vec![section("licences", rows).footer(words.t("settings.about.licencesNote"))]
}

fn host_and_path(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.strip_prefix("www.").unwrap_or(rest).to_owned()
}

/// The host an address or an origin is on, as rows say it.
pub(super) fn host_of(url: &str) -> String {
    let address = host_and_path(url);
    address.split('/').next().unwrap_or_default().to_owned()
}
