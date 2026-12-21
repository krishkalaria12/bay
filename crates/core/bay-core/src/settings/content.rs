//! What each page of Settings says: its name, its line, the words it's found by, its tile on the index, and its sections
//! of rows.

use serde::Serialize;

use super::{
    ClearStage, DefaultBrowser, INDEX, IndexAction, IndexCounts, IndexEntry, LoginSummary, RowKind,
    SearchEntry, SearchRow, SettingsAction as A, SettingsContext, SettingsPage as P,
    SettingsPlatform, SettingsRow, SettingsSection, SettingsTile, Words,
};
use crate::i18n::locale_name;
use crate::js::number_string;
use crate::store::model::{PreferencesUpdate, START_PAGE_HOURS};
use crate::store::{AppLinks, SwipeMode, ThemeChoice, YouTubeCleanup};
use crate::sync::service::{SyncStatus, SyncType};

/// The colours of the index's tiles, white glyphs on them, one per kind of page (as iOS Settings has them).
mod tint {
    pub const GREY: &str = "#8E8E93";
    pub const BLUE: &str = "#3478F6";
    pub const PINK: &str = "#D9488F";
    pub const ORANGE: &str = "#F08C2E";
    pub const INDIGO: &str = "#5E5CE6";
    pub const RED: &str = "#E5484D";
    pub const AMBER: &str = "#F29A1F";
    pub const PURPLE: &str = "#8B5CF6";
    pub const GREEN: &str = "#34A853";
}

/// The custom search engine's id, chosen from its own page.
pub const CUSTOM_ENGINE_ID: &str = "custom";
pub const SOURCE_URL: &str = "https://github.com/krishkalaria12/bay";
pub const ISSUES_URL: &str = "https://github.com/krishkalaria12/bay/issues";

#[derive(Clone, Copy)]
pub(super) struct EntryInfo {
    pub title: &'static str,
    pub keywords: &'static str,
    icon: &'static str,
    tint: Option<&'static str>,
}

impl EntryInfo {
    pub fn tile(&self) -> SettingsTile {
        SettingsTile {
            icon: self.icon.into(),
            tint: self.tint.map(Into::into),
        }
    }
}

struct PageMeta {
    title: &'static str,
    blurb: Option<&'static str>,
    entry: Option<EntryInfo>,
    nested: &'static [P],
}

macro_rules! info {
    ($title:expr, $kw:literal, $icon:expr, $tint:expr) => {
        EntryInfo {
            title: $title,
            keywords: concat!("settings.keywords.", $kw),
            icon: $icon,
            tint: $tint,
        }
    };
}

macro_rules! idx {
    ($kw:literal, $title:expr, $icon:expr, $tint:expr $(, $nested:expr)?) => {
        PageMeta {
            title: $title,
            blurb: Some(concat!("settings.blurb.", $kw)),
            entry: Some(info!($title, $kw, $icon, $tint)),
            nested: idx!(@n $($nested)?),
        }
    };
    (@n) => { &[] };
    (@n $nested:expr) => { $nested };
}

const fn sub(title: &'static str, blurb: Option<&'static str>) -> PageMeta {
    PageMeta {
        title,
        blurb,
        entry: None,
        nested: &[],
    }
}

fn page_meta(page: P) -> PageMeta {
    use tint::*;
    const GEN_SUB: &[P] = &[P::DefaultBrowser, P::Language, P::Swipe, P::AppLinks];
    const TAB_SUB: &[P] = &[P::Archive, P::StartPage];
    match page {
        P::General => idx!(
            "general",
            "settings.page.general",
            "settings",
            Some(GREY),
            GEN_SUB
        ),
        P::Search => idx!("search", "settings.page.search", "search", Some(BLUE)),
        P::Appearance => idx!("appearance", "settings.appearance", "palette", Some(PINK)),
        P::Tabs => idx!("tabs", "settings.page.tabs", "tabs", Some(ORANGE), TAB_SUB),
        P::Sync => idx!("sync", "settings.page.sync", "sync", Some(GREEN)),
        P::Privacy => idx!("privacy", "settings.privacy", "lock", Some(INDIGO)),
        P::Passwords => idx!("passwords", "settings.page.passwords", "key", Some(GREY)),
        P::Youtube => idx!("youtube", "settings.group.youtube", "video", Some(RED)),
        P::About => idx!("about", "settings.about", "mark", None),
        P::DefaultBrowser => sub(
            "settings.defaultBrowser",
            Some("settings.blurb.defaultBrowser"),
        ),
        P::Language => sub("settings.language", None),
        P::Swipe => sub("settings.swipe", None),
        P::AppLinks => sub("settings.appLinks", None),
        P::CustomEngine => sub("settings.page.customEngine", None),
        P::Wallpaper => sub("settings.wallpaper", None),
        P::AppIcon => sub("settings.group.appIcon", None),
        P::TextSize => sub("settings.pageZoom", None),
        P::SiteFont => sub("settings.siteFont", None),
        P::Archive => sub("settings.archiveInactive", None),
        P::StartPage => sub("settings.startPageAfter", None),
        P::SyncJoin => sub("settings.page.syncJoin", None),
        P::SyncPhrase => sub("settings.page.syncPhrase", None),
    }
}

/// An index entry's name, the words it is found by and its tile. A page a row opens borrows General's.
pub(super) fn entry_info(item: IndexEntry) -> EntryInfo {
    use tint::*;
    let general = info!("settings.page.general", "general", "settings", Some(GREY));
    match item {
        IndexEntry::Page { page } => page_meta(page).entry.unwrap_or(general),
        IndexEntry::Action { action } => match action {
            IndexAction::Bookmarks => {
                info!("settings.bookmarks", "bookmarks", "bookmark", Some(AMBER))
            }
            IndexAction::History => info!("settings.history", "history", "history", Some(PURPLE)),
            IndexAction::Downloads => {
                info!("settings.downloads", "downloads", "download", Some(BLUE))
            }
            IndexAction::Import => info!("settings.import", "import", "import", Some(GREEN)),
            IndexAction::Report => info!("settings.reportProblem", "report", "error", Some(ORANGE)),
        },
    }
}

pub(super) fn page_title(page: P) -> &'static str {
    page_meta(page).title
}

pub(super) fn page_blurb(page: P) -> Option<&'static str> {
    page_meta(page).blurb
}

/// A page's tile in its header: the index's, or the row's glyph for a page a row opens.
pub fn page_tile(page: P) -> Option<SettingsTile> {
    if page.parent().is_none() {
        return Some(entry_info(IndexEntry::Page { page }).tile());
    }
    (page == P::DefaultBrowser).then(|| SettingsTile {
        icon: "globe".into(),
        tint: Some(tint::BLUE.into()),
    })
}

const ARCHIVE_OPTIONS: [(Option<f64>, &str, &str); 5] = [
    (Some(0.5), "halfDay", "halfDayShort"),
    (Some(1.0), "oneDay", "oneDayShort"),
    (Some(7.0), "week", "weekShort"),
    (Some(30.0), "month", "monthShort"),
    (None, "never", "never"),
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

/// Software Bay is built from: `name|licence|url` (prefix `!` = Android-only, `gh:` = GitHub).
const CREDITS: &str = "\
Bay|Apache-2.0|gh:krishkalaria12/bay
Cra|MIT · © 2026 Victor Kildahl|gh:VictorKildahl/cra
Yab|Apache-2.0 · © 2026 Serafim Korablev|gh:yetanotherbrowser/yab
!Chromium|BSD-3-Clause|https://www.chromium.org/
adblock-rust|MPL-2.0|gh:brave/adblock-rust
uBlock Origin|GPL-3.0|gh:gorhill/uBlock
brave/adblock-resources|MPL-2.0|gh:brave/adblock-resources
EasyList, EasyPrivacy|GPL-3.0 / CC BY-SA 3.0|https://easylist.to/
Peter Lowe's list|pgl.yoyo.org|https://pgl.yoyo.org/adservers/
!Material Symbols|Apache-2.0|gh:google/material-design-icons
Inter|OFL-1.1|gh:rsms/inter
Caveat|OFL-1.1|gh:googlefonts/caveat
Literata|OFL-1.1|gh:googlefonts/literata
Nunito|OFL-1.1|gh:googlefonts/nunito
Charis SIL|OFL-1.1|https://software.sil.org/charis/
Lora|OFL-1.1|gh:cyrealtype/Lora-Cyrillic";

/// An enum's name as it is saved: "dark", "edges", "browser".
fn tag(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn label_of<T: PartialEq + Copy>(options: &[(T, &'static str)], value: T) -> Option<&'static str> {
    options.iter().find(|(id, _)| *id == value).map(|(_, l)| *l)
}

fn kebab(camel: &str) -> String {
    let mut out = String::with_capacity(camel.len() + 4);
    for ch in camel.chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// What the index says under an entry's name: the setting it is on, or how many there are.
pub fn index_value(
    entry: IndexEntry,
    ctx: &SettingsContext,
    counts: IndexCounts,
) -> Option<String> {
    index_value_in(entry, ctx, counts, &Words::new(&ctx.locale))
}

pub(super) fn index_value_in(
    item: IndexEntry,
    ctx: &SettingsContext,
    counts: IndexCounts,
    w: &Words,
) -> Option<String> {
    let count = |n: u32, one: &str, many: &str| {
        (n != 0).then(|| {
            if n == 1 {
                w.t(one)
            } else {
                w.with(many, &[("count", n.to_string())])
            }
        })
    };
    match item {
        IndexEntry::Action { action } => match action {
            IndexAction::Bookmarks => count(
                counts.bookmarks,
                "bookmarks.folderOne",
                "bookmarks.folderCount",
            ),
            IndexAction::History => count(
                counts.history,
                "settings.historyOnePage",
                "settings.historyPages",
            ),
            IndexAction::Downloads => count(
                counts.downloads,
                "settings.downloadsOneFile",
                "settings.downloadsFiles",
            ),
            IndexAction::Report => Some(match counts.crashes {
                0 => w.t("settings.reportProblem.detail"),
                1 => w.t("settings.reportProblem.oneError"),
                n => w.with("settings.reportProblem.errors", &[("count", n.to_string())]),
            }),
            IndexAction::Import => None,
        },
        IndexEntry::Page { page } => match page {
            P::Search => engine_name(ctx, w),
            P::Appearance => {
                let k = label_of(&THEMES, ctx.prefs.theme).unwrap_or("settings.theme.system");
                Some(w.t(k))
            }
            P::Privacy => {
                let n = ctx.prefs.blocking_paused_hosts.len();
                if n > 0 {
                    Some(w.with("settings.paused.count", &[("count", n.to_string())]))
                } else {
                    ctx.prefs
                        .block_content
                        .then(|| w.t("settings.blockContent"))
                }
            }
            P::About => Some(ctx.version.clone()),
            P::Sync => {
                (ctx.sync.status != SyncStatus::Off).then(|| sync_status_text(ctx.sync.status, w))
            }
            _ => None,
        },
    }
}

fn engine_name(ctx: &SettingsContext, w: &Words) -> Option<String> {
    if ctx.prefs.search_engine_id == CUSTOM_ENGINE_ID {
        return Some(w.t("settings.customEngine"));
    }
    ctx.engines
        .iter()
        .find(|e| e.id == ctx.prefs.search_engine_id)
        .map(|e| e.name.clone())
}

fn default_value(ctx: &SettingsContext, w: &Words) -> Option<String> {
    match ctx.default_browser {
        DefaultBrowser::Default => Some(w.t("settings.default.yes")),
        DefaultBrowser::Not => Some(w.t("settings.default.no")),
        _ => None,
    }
}

fn start_page_label(hours: Option<i64>, w: &Words) -> String {
    match hours {
        None => w.t("settings.startPage.never"),
        Some(1) => w.t("settings.startPage.oneHour"),
        Some(h) => w.with("settings.startPage.hours", &[("hours", h.to_string())]),
    }
}

fn row(id: impl Into<String>, tid: impl Into<String>, label: String, kind: RowKind) -> SettingsRow {
    SettingsRow {
        id: id.into(),
        test_id: tid.into(),
        label,
        detail: None,
        value: None,
        icon: None,
        kind,
        danger: false,
        disabled: false,
    }
}

impl SettingsRow {
    fn icon(mut self, icon: &str) -> Self {
        self.icon = Some(icon.into());
        self
    }
    fn value(mut self, v: impl Into<Option<String>>) -> Self {
        self.value = v.into();
        self
    }
    fn detail(mut self, d: impl Into<Option<String>>) -> Self {
        self.detail = d.into();
        self
    }
    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
}

fn sec(id: &str, rows: Vec<SettingsRow>) -> SettingsSection {
    SettingsSection {
        id: id.into(),
        title: None,
        rows,
        footer: None,
        footer_test_id: None,
    }
}

fn one(id: &str, r: SettingsRow) -> SettingsSection {
    sec(id, vec![r])
}

impl SettingsSection {
    fn title(mut self, t: impl Into<Option<String>>) -> Self {
        self.title = t.into();
        self
    }
    fn footer(mut self, f: String) -> Self {
        self.footer = Some(f);
        self
    }
    fn footer_tid(mut self, id: &str) -> Self {
        self.footer_test_id = Some(id.into());
        self
    }
}

fn toggle(id: &str, tid: &str, label: String, on: bool, set: impl Fn(bool) -> A) -> SettingsRow {
    let kind = RowKind::Toggle {
        on,
        when_on: set(true),
        when_off: set(false),
    };
    row(id, tid, label, kind)
}

fn choice(
    id: impl Into<String>,
    tid: impl Into<String>,
    label: String,
    selected: bool,
    action: A,
) -> SettingsRow {
    row(id, tid, label, RowKind::Choice { selected, action })
}

fn opens(id: &str, tid: &str, label: String, page: P) -> SettingsRow {
    row(
        id,
        tid,
        label,
        RowKind::Page {
            page,
            checked: false,
        },
    )
}

fn act(id: &str, tid: &str, label: String, action: A) -> SettingsRow {
    row(id, tid, label, RowKind::Action { action })
}

fn info_row(id: &str, tid: &str, label: String) -> SettingsRow {
    row(id, tid, label, RowKind::Info)
}

fn sub_row(page: P, icon: &str, val: impl Into<Option<String>>, w: &Words) -> SettingsRow {
    let name = page.name();
    opens(
        name,
        &format!("settings-{}", kebab(name)),
        w.t(page_title(page)),
        page,
    )
    .icon(icon)
    .value(val)
}

fn change(update: PreferencesUpdate) -> A {
    A::Change { update }
}

macro_rules! pref_change {
    ($field:ident => $val:expr) => {
        change(PreferencesUpdate {
            $field: Some($val),
            ..Default::default()
        })
    };
}

macro_rules! pref_toggle {
    ($id:expr, $tid:expr, $label:expr, $val:expr, $field:ident) => {
        toggle($id, $tid, $label, $val, |on| pref_change!($field => on))
    };
}

fn enum_choices<T: Copy + PartialEq + Serialize>(
    sec_id: &str,
    opts: &[(T, &str)],
    (id_pre, tid_pre): (&str, &str),
    cur: T,
    note: &str,
    w: &Words,
    make: impl Fn(T) -> A,
) -> SettingsSection {
    let rows = opts
        .iter()
        .map(|(v, lbl)| {
            let id = tag(v);
            choice(
                format!("{id_pre}{id}"),
                format!("{tid_pre}{id}"),
                w.t(lbl),
                cur == *v,
                make(*v),
            )
        })
        .collect();
    sec(sec_id, rows).footer(w.t(note))
}

fn choice_page<T: Copy + PartialEq + Serialize>(
    page: P,
    opts: &[(T, &str)],
    cur: T,
    note: &str,
    w: &Words,
    make: impl Fn(T) -> A,
) -> Vec<SettingsSection> {
    let tid = format!("settings-{}-", kebab(page.name()));
    vec![enum_choices(
        page.name(),
        opts,
        ("", &tid),
        cur,
        note,
        w,
        make,
    )]
}

/// A page's sections, top to bottom.
pub fn sections(page: P, ctx: &SettingsContext) -> Vec<SettingsSection> {
    sections_in(page, ctx, &Words::new(&ctx.locale))
}

pub(super) fn sections_in(page: P, ctx: &SettingsContext, w: &Words) -> Vec<SettingsSection> {
    let t = |k: &str| w.t(k);
    let p = &ctx.prefs;

    match page {
        P::General => {
            let lang = match ctx.language.saved {
                None => t("settings.language.system"),
                Some(_) => locale_name(&ctx.language.current).to_owned(),
            };
            let sw =
                label_of(&SWIPE_MODES, p.swipe_to_navigate).unwrap_or("settings.swipe.anywhere");
            let al = label_of(&APP_LINKS, p.app_links).unwrap_or("settings.appLinks.app");
            let pull = pref_toggle!(
                "pullToRefresh",
                "settings-pull-refresh",
                t("settings.pullToRefresh"),
                p.pull_to_refresh,
                pull_to_refresh
            )
            .icon("reload");
            let launch = pref_toggle!(
                "openSearchOnLaunch",
                "settings-search-on-launch",
                t("settings.searchOnLaunch"),
                p.open_search_on_launch,
                open_search_on_launch
            )
            .icon("keyboard");
            let welcome = act(
                "showWelcome",
                "settings-show-welcome",
                t("settings.showWelcome"),
                A::ShowWelcome,
            );
            vec![
                sec(
                    "browser",
                    vec![
                        sub_row(P::DefaultBrowser, "globe", default_value(ctx, w), w),
                        sub_row(P::Language, "translate", lang, w),
                    ],
                ),
                sec(
                    "moving",
                    vec![
                        sub_row(P::Swipe, "back", t(sw), w),
                        pull,
                        sub_row(P::AppLinks, "link", t(al), w),
                    ],
                ),
                one("launch", launch).footer(t("settings.searchOnLaunch.detail")),
                one("welcome", welcome).footer(t("settings.showWelcome.note")),
            ]
        }

        P::Search => {
            let name = engine_name(ctx, w).unwrap_or_default();
            let mut rows: Vec<_> = ctx
                .engines
                .iter()
                .map(|e| {
                    let a = A::ChooseEngine { id: e.id.clone() };
                    choice(
                        format!("engine.{}", e.id),
                        format!("settings-engine-{}", e.id),
                        e.name.clone(),
                        e.id == p.search_engine_id,
                        a,
                    )
                })
                .collect();
            let detail = p
                .custom_search_url
                .clone()
                .unwrap_or_else(|| t("settings.customEngine.detail"));
            let kind = RowKind::Page {
                page: P::CustomEngine,
                checked: p.search_engine_id == CUSTOM_ENGINE_ID,
            };
            rows.push(
                row(
                    "engine.custom",
                    "settings-engine-custom",
                    t("settings.customEngine"),
                    kind,
                )
                .detail(detail),
            );
            let sugg_note = if !p.search_suggestions {
                t("settings.searchSuggestions.off")
            } else if name.is_empty() {
                t("settings.searchSuggestions.default")
            } else {
                w.with("settings.searchSuggestions.on", &[("engine", name.clone())])
            };
            let sugg = pref_toggle!(
                "suggestions",
                "settings-suggestions",
                t("settings.searchSuggestions"),
                p.search_suggestions,
                search_suggestions
            );
            vec![
                sec("engine", rows)
                    .title(t("settings.searchEngine"))
                    .footer(w.with("settings.search.engineNote", &[("engine", name)])),
                one("suggestions", sugg).footer(sugg_note),
            ]
        }

        P::Appearance => {
            let theme = enum_choices(
                "theme",
                &THEMES,
                ("theme.", "settings-theme-"),
                p.theme,
                "settings.appearance.note",
                w,
                |v| pref_change!(theme => v),
            )
            .title(t("settings.group.theme"));
            let font = t(&crate::browser::site_font_label(p.site_font));
            let start = sec(
                "startPage",
                vec![
                    sub_row(P::Wallpaper, "wallpaper", ctx.wallpaper_name.clone(), w),
                    sub_row(P::TextSize, "textSize", format!("{}%", p.text_size), w),
                    sub_row(P::SiteFont, "font", font, w),
                ],
            )
            .title(t("settings.group.startPage"));
            let mut out = vec![theme, start];
            if let Some(icon) = &ctx.app_icon_name {
                out.push(
                    one("appIcon", sub_row(P::AppIcon, "mark", icon.clone(), w))
                        .footer(t("settings.appIcon.note")),
                );
            }
            out
        }

        P::Tabs => {
            let arch = ARCHIVE_OPTIONS
                .iter()
                .find(|(d, _, _)| *d == p.archive_after_days)
                .map(|(_, _, s)| t(&format!("settings.archive.{s}")));
            let sp = match p.start_page_after_hours {
                None => t("settings.startPage.never"),
                Some(h) => w.with("settings.startPage.hoursAway", &[("hours", h.to_string())]),
            };
            let mut out = vec![sec(
                "quiet",
                vec![
                    sub_row(P::Archive, "archive", arch, w),
                    sub_row(P::StartPage, "history", sp, w),
                ],
            )];
            if ctx.open_tab_count > 0 {
                let note = if ctx.open_tab_count == 1 {
                    t("settings.exportTabs.one")
                } else {
                    w.with(
                        "settings.exportTabs.count",
                        &[("count", ctx.open_tab_count.to_string())],
                    )
                };
                let r = act(
                    "export",
                    "settings-export-tabs",
                    t("settings.exportTabs"),
                    A::ExportTabs,
                )
                .icon("share");
                out.push(one("export", r).footer(note));
            }
            out
        }

        P::Privacy => privacy(ctx, w),

        P::Passwords => {
            let logins = ctx.logins.as_deref().unwrap_or_default();
            let rows = if logins.is_empty() {
                vec![
                    info_row(
                        "none",
                        "settings-passwords-none",
                        t("settings.passwords.none"),
                    )
                    .icon("key"),
                ]
            } else {
                logins
                    .iter()
                    .map(|l| {
                        let a = A::ForgetLogin {
                            login: LoginSummary::clone(l),
                        };
                        act(
                            &format!("login.{}.{}", l.origin, l.username),
                            &format!("saved-login-{}-{}", l.origin, l.username),
                            l.username.clone(),
                            a,
                        )
                        .icon("key")
                        .detail(l.origin.clone())
                        .value(t("settings.passwords.delete"))
                        .danger()
                    })
                    .collect()
            };
            let title = (!logins.is_empty()).then(|| t("settings.group.passwords"));
            vec![
                sec("saved", rows)
                    .title(title)
                    .footer(t("settings.passwords.note")),
            ]
        }

        P::Youtube => {
            let yt = p.youtube;
            let set = |f: fn(YouTubeCleanup, bool) -> YouTubeCleanup| move |on| pref_change!(youtube => f(yt, on));
            let r1 = toggle(
                "shorts",
                "settings-yt-shorts",
                t("settings.youtube.shorts"),
                yt.shorts,
                set(|y, shorts| YouTubeCleanup { shorts, ..y }),
            );
            let r2 = toggle(
                "suggestions",
                "settings-yt-suggestions",
                t("settings.youtube.suggestions"),
                yt.suggestions,
                set(|y, suggestions| YouTubeCleanup { suggestions, ..y }),
            )
            .detail(t("settings.youtube.suggestionsDetail"));
            let r3 = toggle(
                "distractions",
                "settings-yt-distractions",
                t("settings.youtube.distractions"),
                yt.distractions,
                set(|y, distractions| YouTubeCleanup { distractions, ..y }),
            )
            .detail(t("settings.youtube.distractionsDetail"));
            vec![sec("youtube", vec![r1, r2, r3]).footer(t("settings.youtube.note"))]
        }

        P::About => {
            let link = |url: &str| A::OpenLink { url: url.into() };
            let android = ctx.platform == SettingsPlatform::Android;
            let credits = CREDITS
                .lines()
                .filter_map(|line| {
                    let mut parts = line.splitn(3, '|');
                    let raw = parts.next()?;
                    let (name, only_android) =
                        raw.strip_prefix('!').map_or((raw, false), |n| (n, true));
                    if only_android && !android {
                        return None;
                    }
                    let lic = parts.next()?;
                    let u = parts.next()?;
                    let url = u
                        .strip_prefix("gh:")
                        .map_or_else(|| u.to_owned(), |s| format!("https://github.com/{s}"));
                    Some(
                        act(
                            &format!("credit.{name}"),
                            &format!("settings-credit-{name}"),
                            name.into(),
                            A::OpenLink { url },
                        )
                        .detail(lic.to_owned()),
                    )
                })
                .collect();
            let ver = info_row("version", "settings-about-version", "Bay".into())
                .icon("mark")
                .value(ctx.version.clone());
            let src = act(
                "source",
                "settings-about-source",
                t("settings.about.source"),
                link(SOURCE_URL),
            )
            .icon("link")
            .detail(SOURCE_URL.replacen("https://", "", 1));
            let iss = act(
                "issue",
                "settings-about-issues",
                t("settings.about.issue"),
                link(ISSUES_URL),
            )
            .icon("error")
            .detail(t("settings.about.issueDetail"));
            vec![
                one("bay", ver)
                    .footer(t("settings.about.privacy"))
                    .footer_tid("settings-about-privacy"),
                sec("links", vec![src, iss]),
                sec("licences", credits)
                    .title(t("settings.group.licences"))
                    .footer(t("settings.about.licencesNote")),
            ]
        }

        P::DefaultBrowser => {
            let is_def = ctx.default_browser == DefaultBrowser::Default;
            let fkey = match (is_def, ctx.platform) {
                (true, _) => "settings.default.isDefault",
                (false, SettingsPlatform::Ios) => "settings.default.howIos",
                (false, SettingsPlatform::Android) => "settings.default.howAndroid",
            };
            let bkey = if ctx.platform == SettingsPlatform::Android && !is_def {
                "settings.default.make"
            } else {
                "default.open"
            };
            let st = info_row(
                "state",
                "settings-default-state",
                t("settings.defaultBrowser"),
            )
            .icon("globe")
            .value(default_value(ctx, w));
            vec![
                one("state", st).footer(t(fkey)),
                one(
                    "open",
                    act("open", "default-browser-open", t(bkey), A::MakeDefault),
                ),
            ]
        }

        P::Language => {
            let dev = locale_name(&ctx.language.device).to_owned();
            let sys = choice(
                "system",
                "settings-language-system",
                t("settings.language.system"),
                ctx.language.saved.is_none(),
                A::SetLanguage { locale: None },
            )
            .detail(w.with("settings.language.systemDetail", &[("language", dev)]));
            let mut rows = vec![sys];
            rows.extend(crate::i18n::LOCALE_IDS.iter().map(|&loc| {
                let a = A::SetLanguage {
                    locale: Some(loc.to_owned()),
                };
                choice(
                    loc,
                    format!("settings-language-{loc}"),
                    locale_name(loc).to_owned(),
                    ctx.language.saved.as_deref() == Some(loc),
                    a,
                )
            }));
            vec![sec("language", rows)]
        }

        P::Swipe => choice_page(
            P::Swipe,
            &SWIPE_MODES,
            p.swipe_to_navigate,
            "settings.swipe.note",
            w,
            |v| pref_change!(swipe_to_navigate => v),
        ),
        P::SiteFont => choice_page(
            P::SiteFont,
            &crate::browser::SITE_FONTS,
            p.site_font,
            "settings.siteFont.note",
            w,
            |v| pref_change!(site_font => v),
        ),
        P::AppLinks => choice_page(
            P::AppLinks,
            &APP_LINKS,
            p.app_links,
            "settings.appLinks.note",
            w,
            |v| pref_change!(app_links => v),
        ),

        P::Archive => {
            let rows = ARCHIVE_OPTIONS
                .iter()
                .map(|&(days, lbl, _)| {
                    let id = days.map_or_else(|| "never".to_owned(), number_string);
                    choice(
                        id.clone(),
                        format!("settings-archive-{id}"),
                        t(&format!("settings.archive.{lbl}")),
                        p.archive_after_days == days,
                        A::SetArchiveAfterDays { days },
                    )
                })
                .collect();
            vec![sec("archive", rows).footer(t("settings.archive.note"))]
        }

        P::StartPage => {
            let rows = START_PAGE_HOURS
                .iter()
                .map(|&h| {
                    let id = h.map_or_else(|| "never".to_owned(), |v| v.to_string());
                    choice(
                        id.clone(),
                        format!("settings-start-page-{id}"),
                        start_page_label(h, w),
                        p.start_page_after_hours == h,
                        pref_change!(start_page_after_hours => h.into()),
                    )
                })
                .collect();
            vec![sec("startPage", rows).footer(t("settings.startPage.note"))]
        }

        P::Sync => sync(ctx, w),
        P::CustomEngine | P::Wallpaper | P::AppIcon | P::TextSize | P::SyncJoin | P::SyncPhrase => {
            Vec::new()
        }
    }
}

fn privacy(ctx: &SettingsContext, w: &Words) -> Vec<SettingsSection> {
    let t = |k: &str| w.t(k);
    let p = &ctx.prefs;
    let busy = ctx.clear_stage == ClearStage::Busy;

    let blk = toggle(
        "blockContent",
        "settings-block-content",
        t("settings.blockContent"),
        p.block_content,
        |on| A::SetBlockContent { on },
    )
    .icon("shield")
    .disabled(busy);
    let mut out = vec![
        one("blocking", blk)
            .footer(ctx.blocker_detail.clone())
            .footer_tid("settings-block-content-detail"),
    ];

    if !p.blocking_paused_hosts.is_empty() {
        let rows = p
            .blocking_paused_hosts
            .iter()
            .map(|h| {
                act(
                    &format!("paused.{h}"),
                    &format!("settings-paused-{h}"),
                    h.clone(),
                    A::ResumeBlocking { host: h.clone() },
                )
                .value(t("settings.paused.resume"))
            })
            .collect();
        out.push(
            sec("paused", rows)
                .title(t("settings.group.paused"))
                .footer(t("settings.paused.note")),
        );
    }

    let clear_rows = if ctx.clear_stage == ClearStage::Idle {
        vec![
            act(
                "clearData",
                "settings-clear-data",
                t("settings.clearData"),
                A::AskToClear,
            )
            .icon("delete")
            .danger(),
        ]
    } else {
        let lbl = t(if busy {
            "settings.clearingData"
        } else {
            "settings.clearAllData"
        });
        vec![
            act("clearData", "clear-data-confirm", lbl, A::ConfirmClear)
                .icon("delete")
                .danger()
                .disabled(busy),
            act(
                "keepData",
                "clear-data-cancel",
                t("settings.keepData"),
                A::KeepData,
            )
            .disabled(busy),
        ]
    };
    let clear = match ctx.clear_stage {
        ClearStage::Busy => sec("data", clear_rows)
            .footer(t("settings.clearingWebsiteData"))
            .footer_tid("clear-data-busy"),
        ClearStage::Failed => sec("data", clear_rows)
            .footer(t("settings.clearDataFailed"))
            .footer_tid("clear-data-error"),
        _ => sec("data", clear_rows).footer(t("settings.clearAllData.detail")),
    };

    let amp = pref_toggle!(
        "skipAmp",
        "settings-skip-amp",
        t("settings.skipAmp"),
        p.skip_amp,
        skip_amp
    )
    .icon("link");
    let lock = toggle(
        "lockPrivate",
        "settings-lock-private",
        t("settings.lockPrivate"),
        p.lock_private_tabs,
        |on| A::SetLockPrivateTabs { on },
    )
    .icon("private");
    let tel = toggle(
        "telemetry",
        "settings-telemetry",
        t("settings.telemetry"),
        ctx.telemetry_sharing,
        |on| A::SetTelemetry { on },
    )
    .icon("shield");
    out.extend([
        one("amp", amp).footer(t("settings.skipAmp.detail")),
        one("private", lock).footer(t("settings.lockPrivate.detail")),
        one("telemetry", tel)
            .title(t("settings.telemetry.sent"))
            .footer(t("settings.telemetry.detail"))
            .footer_tid("settings-telemetry-detail"),
        clear,
    ]);
    out
}

pub(super) fn sync_status_text(status: SyncStatus, w: &Words) -> String {
    w.t(match status {
        SyncStatus::Off => "sync.notYet",
        SyncStatus::Syncing => "sync.status.syncing",
        SyncStatus::Synced => "sync.status.synced",
        SyncStatus::Waiting => "sync.status.waiting",
        SyncStatus::Offline => "sync.status.offline",
        SyncStatus::Failed => "sync.status.failed",
    })
}

/// "Synced 5 min ago", and the like.
pub(crate) fn synced_ago(at: i64, now: i64, w: &Words) -> String {
    let m = (now - at).div_euclid(60_000);
    if m < 1 {
        w.t("sync.justNow")
    } else if m < 60 {
        w.with("sync.minutesAgo", &[("count", m.to_string())])
    } else if m < 60 * 24 {
        w.with("sync.hoursAgo", &[("count", (m / 60).to_string())])
    } else {
        w.with("sync.daysAgo", &[("count", (m / (60 * 24)).to_string())])
    }
}

/// The host a tab's row says under its title.
fn host_of(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    rest.find('/').map_or(rest, |i| &rest[..i]).to_owned()
}

fn sync(ctx: &SettingsContext, w: &Words) -> Vec<SettingsSection> {
    let t = |k: &str| w.t(k);
    let v = &ctx.sync;
    let now = ctx.now;

    if v.status == SyncStatus::Off {
        return vec![
            sec(
                "join",
                vec![
                    opens(
                        "joinCode",
                        "sync-join-code",
                        t("sync.join.code"),
                        P::SyncJoin,
                    )
                    .icon("desktop"),
                    opens(
                        "joinPhrase",
                        "sync-join-phrase",
                        t("sync.join.phrase"),
                        P::SyncPhrase,
                    )
                    .icon("key"),
                ],
            )
            .footer(t("sync.join.note")),
        ];
    }

    let ago = |ts: Option<i64>| ts.filter(|&at| at != 0).map(|at| synced_ago(at, now, w));
    let st = info_row("status", "sync-status", t("sync.status"))
        .icon("sync")
        .value(sync_status_text(v.status, w))
        .detail(ago(v.last_synced_at));
    let sync_now =
        act("now", "sync-now", t("sync.now"), A::SyncNow).disabled(v.status == SyncStatus::Syncing);
    let mut out = vec![sec("status", vec![st, sync_now])];

    if !v.devices.is_empty() {
        let rows = v
            .devices
            .iter()
            .map(|d| {
                let val = if d.current {
                    t("sync.thisPhone")
                } else {
                    ago(d.last_seen).unwrap_or_else(|| t("sync.notYet"))
                };
                info_row(
                    &format!("device.{}", d.id),
                    &format!("sync-device-{}", d.id),
                    d.name.clone(),
                )
                .value(val)
            })
            .collect();
        out.push(sec("devices", rows).title(t("sync.devices")));
    }

    for dev in &v.remote_tabs {
        let rows = dev
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                let host = host_of(&tab.url);
                let title = if tab.title.is_empty() {
                    host.clone()
                } else {
                    tab.title.clone()
                };
                let a = A::OpenSyncedTab {
                    url: tab.url.clone(),
                };
                act(
                    &format!("tab.{}.{i}", dev.device_id),
                    &format!("sync-tab-{}-{i}", dev.device_id),
                    title,
                    a,
                )
                .detail(host)
            })
            .collect();
        out.push(
            sec(&format!("tabs.{}", dev.device_id), rows)
                .title(w.with("sync.tabsOn", &[("device", dev.name.clone())])),
        );
    }

    let types = [
        (SyncType::Tabs, "tabs", "tabs", v.types.tabs),
        (
            SyncType::Bookmarks,
            "bookmarks",
            "bookmark",
            v.types.bookmarks,
        ),
        (SyncType::History, "history", "history", v.types.history),
    ];
    let type_rows = types
        .into_iter()
        .map(|(kind, name, icon, on)| {
            toggle(
                &format!("type.{name}"),
                &format!("sync-type-{name}"),
                t(&format!("sync.type.{name}")),
                on,
                move |on| A::SetSyncType { kind, on },
            )
            .icon(icon)
        })
        .collect();
    let leave = act("leave", "sync-leave", t("sync.leave"), A::LeaveSync).danger();
    out.extend([
        sec("what", type_rows)
            .title(t("sync.what"))
            .footer(t("sync.what.note")),
        one("leave", leave).footer(t("sync.leave.note")),
    ]);
    out
}

/// The index as the search reads it: every entry, with its page's rows and those of the pages a row there opens.
pub fn search_entries(ctx: &SettingsContext) -> Vec<SearchEntry> {
    let w = Words::new(&ctx.locale);
    INDEX
        .iter()
        .flat_map(|card| card.iter())
        .map(|entry| {
            let info = entry_info(*entry);
            let rows = match entry {
                IndexEntry::Action { .. } => Vec::new(),
                IndexEntry::Page { page } => {
                    let collect = |p, sub: Option<P>| {
                        sections_in(p, ctx, &w)
                            .into_iter()
                            .flat_map(|s| s.rows)
                            .map(move |r| SearchRow {
                                id: r.id,
                                label: r.label,
                                detail: r.detail,
                                value: if sub.is_some() { None } else { r.value },
                                page: sub,
                            })
                    };
                    collect(*page, None)
                        .chain(
                            page_meta(*page)
                                .nested
                                .iter()
                                .flat_map(|sub| collect(*sub, Some(*sub))),
                        )
                        .collect()
                }
            };
            SearchEntry {
                entry: *entry,
                title: w.t(info.title),
                keywords: w.t(info.keywords),
                rows,
            }
        })
        .collect()
}
