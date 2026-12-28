//! The search over Settings: the rows a query finds, with their values, under the pages they are on. It also reads what
//! is inside a row: a choice's options, so an engine's name finds the engine row, and another device's open tabs.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::rows::{act, opens};
use super::{
    INDEX, RowKind, SETTINGS_PAGES, SettingsAction, SettingsContext, SettingsPage, SettingsRow,
    Words, content,
};

/// At most this many of one device's tabs.
const TABS_SHOWN: usize = 8;

static NOT_A_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}\p{M}]+").unwrap());
static LATIN_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\x{300}-\x{36f}]+").unwrap());
/// Scripts written without spaces: a word can start anywhere.
static NO_SPACES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Han}\p{Hiragana}\p{Katakana}]").unwrap());

/// The results on one page of Settings, or one device's tabs.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SettingsResultGroup {
    /// The page's name, "index" for pages of the index, or `device.<id>`.
    pub id: String,
    /// The way to the page: "Privacy › What's sent".
    pub title: String,
    /// The pages to open when the title is tapped, outermost first; empty when it opens none.
    pub pages: Vec<SettingsPage>,
    pub results: Vec<SettingsFound>,
}

/// A row that was found, as its page draws it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SettingsFound {
    pub row: SettingsRow,
    /// The option inside the row that was found, when the row itself says nothing of it.
    pub option: Option<String>,
}

/// How well something matched; less is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Exact,
    Label,
    Option,
    Detail,
    Keywords,
}

/// A text without what a phone keyboard leaves out: capitals and the marks on Latin letters.
fn fold(text: &str) -> String {
    let marked: String = text.to_lowercase().nfd().collect();
    LATIN_MARK.replace_all(&marked, "").nfc().collect()
}

struct Query {
    whole: String,
    tokens: Vec<String>,
}

impl Query {
    fn new(typed: &str) -> Self {
        let whole = fold(typed.trim());
        let tokens = NOT_A_WORD
            .split(&whole)
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
        Self { whole, tokens }
    }

    /// Whether every word typed starts a word of the text.
    fn finds(&self, text: &str) -> bool {
        let text = fold(text);
        self.tokens.iter().all(|token| {
            if NO_SPACES.is_match(token) {
                text.contains(token.as_str())
            } else {
                NOT_A_WORD
                    .split(&text)
                    .any(|word| word.starts_with(token.as_str()))
            }
        })
    }

    fn name(&self, label: &str) -> Option<Rank> {
        if fold(label) == self.whole {
            Some(Rank::Exact)
        } else {
            self.finds(label).then_some(Rank::Label)
        }
    }

    /// How the row matches, with the option that did.
    fn row(&self, row: &SettingsRow, section: Option<&str>) -> Option<(Rank, Option<String>)> {
        if let Some(rank) = self.name(&row.label) {
            return Some((rank, None));
        }
        if let Some(option) = inside(row).find(|label| self.finds(label)) {
            return Some((Rank::Option, Some(option.to_owned())));
        }
        let mut texts = vec![row.label.as_str()];
        texts.extend(row.detail.as_deref());
        texts.extend(row.value.as_deref());
        texts.extend(section);
        self.finds(&texts.join(" ")).then_some((Rank::Detail, None))
    }
}

/// The names of what a row's sheet holds.
fn inside(row: &SettingsRow) -> Box<dyn Iterator<Item = &str> + '_> {
    match &row.kind {
        RowKind::Choices {
            options, custom, ..
        } => Box::new(
            options
                .iter()
                .map(|option| option.label.as_str())
                .chain(custom.iter().map(|custom| custom.label.as_str())),
        ),
        RowKind::Sheet { actions } => Box::new(actions.iter().map(|action| action.label.as_str())),
        _ => Box::new(std::iter::empty()),
    }
}

type Ranked = Vec<(Rank, SettingsFound)>;

/// The group with its best results first, and how good the best is.
fn group(
    id: String,
    title: String,
    pages: Vec<SettingsPage>,
    mut found: Ranked,
) -> Option<(Rank, SettingsResultGroup)> {
    found.sort_by_key(|(rank, _)| *rank);
    let best = found.first()?.0;
    let results = found.into_iter().map(|(_, found)| found).collect();
    Some((
        best,
        SettingsResultGroup {
            id,
            title,
            pages,
            results,
        },
    ))
}

/// The index's own rows, by name or by the words a page is known by.
fn pages(query: &Query, ctx: &SettingsContext, words: &Words) -> Ranked {
    INDEX
        .into_iter()
        .flatten()
        .filter_map(|page| {
            let title = words.t(content::page_title(*page));
            let rank = query.name(&title).or_else(|| {
                let known = format!("{title} {}", content::keywords(*page, words));
                query.finds(&known).then_some(Rank::Keywords)
            })?;
            let icon = content::page_tile(*page)?.icon;
            let id = format!("page.{}", page.name());
            let test_id = format!("settings-page-{}", page.name());
            let row = opens(&id, &test_id, &icon, title, *page)
                .value(content::index_value(*page, ctx, words));
            Some((rank, SettingsFound { row, option: None }))
        })
        .collect()
}

fn rows(query: &Query, page: SettingsPage, ctx: &SettingsContext, words: &Words) -> Ranked {
    content::sections(page, ctx, words)
        .into_iter()
        .flat_map(|section| {
            let title = section.title;
            section
                .rows
                .into_iter()
                .map(move |row| (title.clone(), row))
        })
        .filter_map(|(section, row)| {
            let (rank, option) = query.row(&row, section.as_deref())?;
            Some((rank, SettingsFound { row, option }))
        })
        .collect()
}

/// What is open on the other computers of the sync chain, one group a computer.
fn devices(
    query: &Query,
    ctx: &SettingsContext,
    words: &Words,
) -> Vec<(Rank, SettingsResultGroup)> {
    if !ctx.sync.types.tabs || ctx.sync.status == crate::sync::service::SyncStatus::Off {
        return Vec::new();
    }
    ctx.sync
        .remote_tabs
        .iter()
        .filter_map(|device| {
            let title = words.with("sync.tabsOn", &[("device", device.name.clone())]);
            let seen = device.last_seen_ms;
            let status = (ctx.sync.status == crate::sync::service::SyncStatus::Offline)
                .then(|| words.t("sync.status.offline"));
            let age = (seen > 0).then(|| super::sync::synced_ago(seen, ctx.now, words));
            let found = device
                .tabs
                .iter()
                .enumerate()
                .filter_map(|(at, tab)| {
                    let site = content::host_of(&tab.url);
                    let label = if tab.title.is_empty() {
                        site.clone()
                    } else {
                        tab.title.clone()
                    };
                    let id = format!("tab.{}.{at}", device.device_id);
                    let row = act(
                        id.clone(),
                        format!("settings-{id}"),
                        "globe",
                        label,
                        SettingsAction::OpenSyncedTab {
                            space_id: ctx.active_space_id.clone(),
                            device_id: device.device_id.clone(),
                            url: tab.url.clone(),
                        },
                    )
                    .detail(Some(
                        [status.as_deref(), age.as_deref(), Some(&site)]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>()
                            .join(" · "),
                    ));
                    let (rank, option) = query.row(&row, Some(&title))?;
                    Some((rank, SettingsFound { row, option }))
                })
                .take(TABS_SHOWN)
                .collect();
            group(
                format!("device.{}", device.device_id),
                title.clone(),
                Vec::new(),
                found,
            )
        })
        .collect()
}

/// What a query finds, the groups with the closest matches first.
pub(super) fn search(
    typed: &str,
    ctx: &SettingsContext,
    words: &Words,
) -> Vec<SettingsResultGroup> {
    let query = Query::new(typed);
    if query.tokens.is_empty() {
        return Vec::new();
    }
    let index = group(
        "index".into(),
        words.t("settings.title"),
        Vec::new(),
        pages(&query, ctx, words),
    );
    let mut groups: Vec<_> = index
        .into_iter()
        .chain(SETTINGS_PAGES.into_iter().filter_map(|page| {
            let path = page.path();
            let names: Vec<String> = path
                .iter()
                .map(|page| words.t(content::page_title(*page)))
                .collect();
            group(
                page.name().into(),
                names.join(" › "),
                path,
                rows(&query, page, ctx, words),
            )
        }))
        .chain(devices(&query, ctx, words))
        .collect();
    groups.sort_by_key(|(best, _)| *best);
    groups.into_iter().map(|(_, group)| group).collect()
}
