//! Settings › Privacy › Clear browsing data: how far back, what to clear with what each costs, and a button that names
//! what it will do. The store does the clearing (`BrowserStore::clear_browsing_data`).

use super::rows::{Choices, act, option, section, tag, toggle};
use super::{
    SettingsAction, SettingsConfirm, SettingsContext, SettingsRow, SettingsSection, Words,
};
use crate::store::{ClearChoice, ClearKind, ClearRange};
use crate::sync::service::SyncStatus;

/// How many kinds the button names one by one. More than that and it counts the rest.
const NAMED: usize = 3;

fn icon(kind: ClearKind) -> &'static str {
    match kind {
        ClearKind::History => "history",
        ClearKind::Downloads => "download",
        ClearKind::Archive => "archive",
        ClearKind::Cache => "file",
        ClearKind::Cookies => "globe",
        ClearKind::Tabs => "tabs",
        ClearKind::Pins => "pin",
        ClearKind::Bookmarks => "bookmark",
    }
}

/// Whether this phone can clear the kind. Without a cache of its own to clear, it goes with the cookies.
fn offered(kind: ClearKind, ctx: &SettingsContext) -> bool {
    kind != ClearKind::Cache || ctx.engine_clears.cache_alone
}

/// Whether clearing the kind reaches the other devices of the sync chain.
fn syncs(kind: ClearKind, ctx: &SettingsContext) -> bool {
    ctx.sync.status != SyncStatus::Off
        && match kind {
            ClearKind::History => ctx.sync.types.history,
            ClearKind::Bookmarks => ctx.sync.types.bookmarks,
            ClearKind::Pins => true,
            _ => false,
        }
}

/// Whether the kind goes whole even when the range is short.
fn is_whole(kind: ClearKind, ctx: &SettingsContext) -> bool {
    match kind {
        ClearKind::Pins => true,
        ClearKind::Cookies | ClearKind::Cache => !ctx.engine_clears.ranged,
        _ => false,
    }
}

/// What clearing the kind costs, then what it can't do: stop at the range, or stay on this phone.
fn cost(kind: ClearKind, ctx: &SettingsContext, words: &Words) -> String {
    let mut text = words.t(&format!("clear.kind.{}.detail", tag(&kind)));
    if ctx.clear.range != ClearRange::All && is_whole(kind, ctx) {
        text = words.sentences(&[text, words.t("clear.whole")]);
    }
    if syncs(kind, ctx) {
        text = words.sentences(&[text, words.t("clear.synced")]);
    }
    text
}

/// "Clear history, cached files and 2 more".
fn button(kinds: &[ClearKind], words: &Words) -> String {
    let mut names: Vec<String> = kinds
        .iter()
        .map(|kind| words.t(&format!("clear.name.{}", tag(kind))))
        .collect();
    if names.len() > NAMED {
        let rest = names.len() - (NAMED - 1);
        names.truncate(NAMED - 1);
        names.push(words.with("clear.name.more", &[("count", rest.to_string())]));
    }
    let Some(last) = names.pop() else {
        return words.t("clear.action.none");
    };
    let what = if names.is_empty() {
        last
    } else {
        let first = names.join(&words.t("clear.name.comma"));
        words.with("clear.name.and", &[("a", first), ("b", last)])
    };
    let text = words.with("clear.action", &[("what", what)]);
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn clear_row(ctx: &SettingsContext, words: &Words) -> SettingsRow {
    let choice = ClearChoice {
        range: ctx.clear.range,
        kinds: ClearKind::EVERY
            .into_iter()
            .filter(|kind| ctx.clear.has(*kind) && offered(*kind, ctx))
            .collect(),
    };
    let label = button(&choice.kinds, words);
    let mut lost: Vec<String> = choice
        .kinds
        .iter()
        .filter(|kind| kind.is_missed())
        .map(|kind| cost(*kind, ctx, words))
        .collect();
    let confirm = (!lost.is_empty()).then(|| {
        lost.push(words.t("clear.confirm.last"));
        SettingsConfirm {
            id: "clear-data".into(),
            title: words.t("clear.confirm"),
            detail: words.sentences(&lost),
            action: label.clone(),
            cancel: words.t("settings.confirm.cancel"),
        }
    });
    act(
        "clear",
        "settings-clear-now",
        "delete",
        label,
        SettingsAction::Clear {
            choice: choice.clone(),
        },
    )
    .danger()
    .disabled(choice.kinds.is_empty())
    .confirm(confirm)
}

pub(super) fn sections(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let ranges = ClearRange::EVERY
        .iter()
        .map(|range| {
            let id = tag(range);
            option(
                id.clone(),
                format!("settings-clear-range-{id}"),
                words.t(&format!("clear.range.{id}")),
                ctx.clear.range == *range,
                SettingsAction::SetClearRange { range: *range },
            )
        })
        .collect();
    let kinds = ClearKind::EVERY
        .into_iter()
        .filter(|kind| offered(*kind, ctx))
        .map(|kind| {
            let id = tag(&kind);
            let name = match kind {
                ClearKind::Cookies if !ctx.engine_clears.cache_alone => "siteFiles",
                _ => id.as_str(),
            };
            toggle(
                &format!("clear.{id}"),
                &format!("settings-clear-{id}"),
                icon(kind),
                words.t(&format!("clear.kind.{name}")),
                ctx.clear.has(kind),
                |on| SettingsAction::SetClearKind { kind, on },
            )
            .detail(Some(cost(kind, ctx, words)))
        })
        .collect();
    vec![
        section(
            "range",
            vec![Choices::of(ranges, None).row(
                "clear.range",
                "settings-clear-range",
                "history",
                words.t("clear.range"),
            )],
        ),
        section("kinds", kinds)
            .title(words.t("clear.kinds"))
            .footer(words.t("clear.note")),
        section("clear", vec![clear_row(ctx, words)]),
    ]
}
