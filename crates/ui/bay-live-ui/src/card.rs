//! A live item's card on hover (components/activity/LiveItemCard.tsx): a pull request's author, title, checks (their
//! bar, the failing ones), conflicts, review, comments and size; a document's kind, place and last edit.

use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Duration;

use bay_live::preview;
use bay_live::{CheckState, LiveItem, Mergeable, PullRequestCheck};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::Icon;
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, ListRow, ink, letter_tile, separator, text, typed,
};
use gpui::AnimationExt as _;
use gpui::{AnyElement, Context, MouseButton, SharedString, div, img, prelude::*, px};

use super::block::{LiveColors, live_colors, site_icon};
use crate::LiveWindow;

/// How wide the card is for a pull request, and for a document.
const PR_WIDTH: f32 = 300.;
const DOC_WIDTH: f32 = 280.;
/// The author's picture.
const AVATAR: f32 = 20.;
/// How high the checks' bar is, and how long its running part takes to pulse.
const CHECKS_BAR: f32 = 6.;
const PULSE: Duration = Duration::from_millis(1400);

thread_local! {
    /// The cards showing all their failing checks.
    static SHOW_ALL: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// The card's body and width for `key` ("<folder>|<item>"), or None when the item has gone.
pub fn card<W: LiveWindow>(
    view: &W,
    theme: &Theme,
    key: &str,
    cx: &mut Context<W>,
) -> Option<(AnyElement, f32)> {
    let (folder, item_id) = key.split_once('|')?;
    let item = super::read(|s| s.find_item(folder, item_id).cloned())?;
    let roles = theme.roles(Ground::Panel);
    Some(match &item.pr {
        Some(_) => (pull_request(view, &roles, folder, &item, cx), PR_WIDTH),
        None => (document(view, theme, &roles, &item, cx), DOC_WIDTH),
    })
}

fn avatar<W: LiveWindow>(
    name: &str,
    uri: Option<&str>,
    roles: &Roles,
    cx: &mut Context<W>,
) -> AnyElement {
    let image = uri
        .filter(|uri| !uri.is_empty())
        .and_then(|uri| super::avatars::image(uri, cx));
    match image {
        Some(image) => img(image)
            .size(px(AVATAR))
            .flex_none()
            .rounded_full()
            .into_any_element(),
        None => {
            let initials = preview::initials(name);
            let first = initials.chars().next().map(String::from);
            letter_tile(roles, first.as_deref().unwrap_or_default(), AVATAR)
                .rounded_full()
                .into_any_element()
        }
    }
}

fn status_line(
    symbol: &'static str,
    tint: gpui::Rgba,
    words: impl Into<SharedString>,
    roles: &Roles,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::LABEL))
        .child(Icon::new(symbol).size(11.).color(tint))
        .child(
            text(TextRole::Support, roles.text, words)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
}

fn tint(name: &str, colors: &LiveColors, roles: &Roles) -> gpui::Rgba {
    if name == "secondary" {
        ink(roles.text_second)
    } else {
        colors.named(name)
    }
}

/// The checks' bar (CIProgressBar): passed, running and failing, each as wide as its count.
fn checks_bar(
    checks: &[PullRequestCheck],
    colors: &LiveColors,
    roles: &Roles,
    reduced: bool,
) -> AnyElement {
    let count = |f: &dyn Fn(CheckState) -> bool| checks.iter().filter(|c| f(c.state)).count();
    let success = count(&|s| matches!(s, CheckState::Success | CheckState::Neutral));
    let pending = count(&|s| matches!(s, CheckState::Pending | CheckState::Queued));
    let failure = count(&|s| s == CheckState::Failure);
    let total = (success + pending + failure).max(1) as f32;
    let part = |n: usize, fill: gpui::Rgba| {
        (n > 0).then(|| {
            div()
                .flex_shrink(1.)
                .w(gpui::relative(n as f32 / total))
                .h_full()
                .bg(fill)
        })
    };
    // Running checks pulse: 700 ms down to 0.45 and back, in-out quad, over and over.
    let running = part(pending, colors.pending).map(|d| {
        if reduced {
            return d.into_any_element();
        }
        d.with_animation(
            "live-checks-pulse",
            gpui::Animation::new(PULSE).repeat().with_max_fps(30.),
            |d, t| {
                let leg = if t < 0.5 { t * 2. } else { 2. - t * 2. };
                let eased = if leg < 0.5 {
                    2. * leg * leg
                } else {
                    1. - (-2. * leg + 2.).powi(2) / 2.
                };
                d.opacity(1. - 0.55 * eased)
            },
        )
        .into_any_element()
    });
    div()
        .h(px(CHECKS_BAR))
        .w_full()
        .rounded_full()
        .overflow_hidden()
        .flex()
        .gap(px(space::HAIR))
        .bg(ink(roles.track))
        .children(part(success, colors.success))
        .children(running)
        .children(part(failure, colors.failure))
        .into_any_element()
}

fn title(item: &LiveItem, roles: &Roles) -> gpui::Div {
    text(TextRole::Section, roles.text, item.title.clone())
}

fn pull_request<W: LiveWindow>(
    view: &W,
    roles: &Roles,
    folder: &str,
    item: &LiveItem,
    cx: &mut Context<W>,
) -> AnyElement {
    let colors = live_colors(roles.dark);
    let Some(pr) = item.pr.as_ref() else {
        return div().into_any_element();
    };
    let card_key = format!("{folder}|{}", item.id);
    let show_all = SHOW_ALL.with_borrow(|s| s.contains(&card_key));
    let failing: Vec<&PullRequestCheck> = pr
        .checks
        .iter()
        .filter(|c| c.state == CheckState::Failure)
        .collect();
    let shown = if show_all {
        failing.len()
    } else {
        failing.len().min(3)
    };
    let open = |url: String| {
        let (host, window) = (view.live_host(), view.window_id().to_owned());
        cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            this.dismiss_hover(cx);
            super::open_url(&host, &window, &url, cx);
        })
    };
    let failing_rows: Vec<AnyElement> = failing
        .iter()
        .take(shown)
        .enumerate()
        .map(|(i, c)| match c.url.clone() {
            Some(url) => ListRow::new(("live-check", i), c.name.clone(), roles)
                .role(gpui::Role::Link)
                .lead(
                    Icon::new("xmark")
                        .size(9.)
                        .weight(700)
                        .color(colors.failure),
                )
                .control(
                    Icon::new("arrow.up.forward")
                        .size(9.)
                        .color(ink(roles.icon)),
                )
                .on_click(open(url))
                .into_any_element(),
            None => status_line("xmark", colors.failure, c.name.clone(), roles)
                .h(px(ListRow::HEIGHT))
                .px(px(space::SMALL))
                .into_any_element(),
        })
        .collect();
    let more = (!show_all && failing.len() > 3).then(|| {
        let key = card_key.clone();
        div().flex().child(
            Button::new(
                "live-checks-all",
                format!("Show All {} Failures", failing.len()),
                roles,
            )
            .kind(ButtonKind::Plain)
            .size(ButtonSize::Small)
            .on_click(cx.listener(move |_, _: &gpui::ClickEvent, _, cx| {
                SHOW_ALL.with_borrow_mut(|s| s.insert(key.clone()));
                cx.notify();
            })),
        )
    });
    let checks = preview::checks_line(pr).map(|(symbol, tone, words)| {
        div()
            .flex()
            .flex_col()
            .gap(px(space::LABEL))
            .child(checks_bar(
                &pr.checks,
                &colors,
                roles,
                bay_widgets::motion::reduced(cx),
            ))
            .child(status_line(
                symbol,
                tint(tone, &colors, roles),
                words,
                roles,
            ))
            .when(!failing_rows.is_empty(), |d| {
                d.child(div().flex().flex_col().children(failing_rows))
            })
            .children(more)
    });
    let conflict = (pr.mergeable == Mergeable::Conflicting).then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .child(
                status_line(
                    "exclamationmark.triangle.fill",
                    colors.conflict,
                    "This branch has conflicts",
                    roles,
                )
                .flex_1()
                .min_w_0(),
            )
            .child(
                Button::new("live-resolve", "Resolve Conflicts", roles)
                    .size(ButtonSize::Small)
                    .on_click(open(format!("{}/conflicts", item.url))),
            )
    });
    let review = preview::review_line(pr, item.section)
        .map(|(symbol, tone, words)| status_line(symbol, tint(tone, &colors, roles), words, roles));
    let open_item = {
        let (host, window, folder, item) = (
            view.live_host(),
            view.window_id().to_owned(),
            folder.to_owned(),
            item.clone(),
        );
        cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            this.dismiss_hover(cx);
            super::open_item(&host, &window, &folder, &item, false, cx);
        })
    };
    let diff = (pr.additions > 0 || pr.deletions > 0).then(|| {
        typed(div(), TextRole::Support)
            .flex()
            .text_color(ink(roles.text_second))
            .child(
                div()
                    .text_color(colors.success)
                    .child(SharedString::from(format!("+{}", pr.additions))),
            )
            .child(
                div()
                    .ml(px(space::TIGHT))
                    .text_color(colors.failure)
                    .child(SharedString::from(format!("−{}", pr.deletions))),
            )
            .child(SharedString::from(preview::files_text(pr)))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(space::SMALL))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(avatar(&pr.author, pr.author_avatar.as_deref(), roles, cx))
                .child(
                    typed(div(), TextRole::Support)
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(ink(roles.text_second))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(ink(roles.text))
                                .child(SharedString::from(pr.author.clone())),
                        )
                        .child(
                            div().min_w_0().truncate().child(SharedString::from(format!(
                                " · {} #{}",
                                pr.repo, pr.number
                            ))),
                        ),
                )
                .when(pr.draft, |d| {
                    d.child(
                        text(TextRole::Badge, roles.text_second, "Draft")
                            .flex_none()
                            .px(px(space::LABEL))
                            .rounded(px(corner::MARK))
                            .bg(ink(roles.selected)),
                    )
                }),
        )
        .child(title(item, roles).line_clamp(3))
        .children(checks)
        .children(conflict)
        .children(review)
        .child(separator(roles).mx_0().my_0())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::ITEM))
                .child(
                    // Its symbol lines up with the card's text.
                    div().ml(px(-ButtonSize::Small.padding())).child(
                        Button::new("live-comments", preview::comments_text(pr), roles)
                            .kind(ButtonKind::Plain)
                            .size(ButtonSize::Small)
                            .icon("bubble.left")
                            .on_click(open_item),
                    ),
                )
                .child(div().flex_1())
                .children(diff),
        )
        .into_any_element()
}

fn document<W: LiveWindow>(
    view: &W,
    theme: &Theme,
    roles: &Roles,
    item: &LiveItem,
    cx: &mut Context<W>,
) -> AnyElement {
    let icon = site_icon(
        &view.live_host(),
        &item.url,
        item.icon.as_deref(),
        theme,
        space::BLOCK,
        cx,
    );
    let line = |words: String| text(TextRole::Support, roles.text_second, words).truncate();
    div()
        .flex()
        .flex_col()
        .gap(px(space::LABEL))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(icon)
                .child(title(item, roles).flex_1().min_w_0().line_clamp(2)),
        )
        .child(line(preview::doc_place(item)))
        .children(preview::doc_edited(item, super::now()).map(line))
        .into_any_element()
}
