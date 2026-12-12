//! A live item's card on hover (components/activity/LiveItemCard.tsx): a pull request's author, title, checks (their
//! bar, the failing ones), conflicts, review, comments and size; a document's kind, place and last edit.

use std::cell::RefCell;
use std::collections::HashSet;

use bay_live::preview;
use bay_live::{CheckState, LiveItem, Mergeable, PullRequestCheck};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::AnimationExt as _;
use gpui::{AnyElement, Context, MouseButton, SharedString, div, img, prelude::*, px};

use super::block::{LiveColors, live_colors, site_icon};
use crate::LiveWindow;

/// How wide the card is for a pull request, and for a document.
const PR_WIDTH: f32 = 300.;
const DOC_WIDTH: f32 = 280.;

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
    Some(match &item.pr {
        Some(_) => (pull_request(view, theme, folder, &item, cx), PR_WIDTH),
        None => (document(view, theme, &item, cx), DOC_WIDTH),
    })
}

fn avatar<W: LiveWindow>(
    name: &str,
    uri: Option<&str>,
    theme: &Theme,
    cx: &mut Context<W>,
) -> AnyElement {
    let image = uri
        .filter(|uri| !uri.is_empty())
        .and_then(|uri| super::avatars::image(uri, cx));
    if let Some(image) = image {
        return img(image)
            .size(px(20.))
            .flex_none()
            .rounded(px(10.))
            .into_any_element();
    }
    div()
        .size(px(20.))
        .flex_none()
        .rounded(px(10.))
        .bg(color(if theme.dark { "#4A4A4F" } else { "#D5D5DA" }))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(8.4))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_primary))
        .child(SharedString::from(preview::initials(name)))
        .into_any_element()
}

fn status_line(symbol: &'static str, tint: gpui::Rgba, text: String, theme: &Theme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(Icon::new(symbol).size(11.).color(tint))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(color(&theme.text_primary))
                .child(SharedString::from(text)),
        )
}

fn tint(name: &str, colors: &LiveColors, theme: &Theme) -> gpui::Rgba {
    if name == "secondary" {
        color(&theme.text_secondary)
    } else {
        colors.named(name)
    }
}

/// The checks' bar (CIProgressBar): passed, running and failing, each as wide as its count.
fn checks_bar(checks: &[PullRequestCheck], colors: &LiveColors, reduced: bool) -> AnyElement {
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
            gpui::Animation::new(std::time::Duration::from_millis(1400)).repeat(),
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
        .h(px(6.))
        .w_full()
        .rounded(px(3.))
        .overflow_hidden()
        .flex()
        .gap(px(2.))
        .bg(colors.ci_track)
        .children(part(success, colors.success))
        .children(running)
        .children(part(failure, colors.failure))
        .into_any_element()
}

fn link_button(id: String, title: &'static str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .h(px(24.))
        .px(px(9.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .bg(color(&theme.url_pill))
        .hover(|d| d.bg(color(&theme.toolbar_hover)))
        .active(|d| d.bg(color(&theme.toolbar_pressed)))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color(&theme.text_primary))
        .child(title)
}

fn pull_request<W: LiveWindow>(
    view: &W,
    theme: &Theme,
    folder: &str,
    item: &LiveItem,
    cx: &mut Context<W>,
) -> AnyElement {
    let colors = live_colors(theme.dark);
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
        .map(|(i, c)| {
            let row = div()
                .id(("live-check", i))
                .group("live-check")
                .h(px(24.))
                .px(px(5.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .hover(|d| d.bg(color(&theme.row_hover)))
                .child(
                    Icon::new("xmark")
                        .size(9.)
                        .weight(700)
                        .color(colors.failure),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(16.))
                        .text_size(px(12.))
                        .text_color(color(&theme.text_primary))
                        .child(bay_widgets::fade_text(c.name.clone())),
                )
                .child(
                    div()
                        .invisible()
                        .group_hover("live-check", |d| d.visible())
                        .child(
                            Icon::new("arrow.up.forward")
                                .size(9.)
                                .color(color(&theme.text_secondary)),
                        ),
                );
            match c.url.clone() {
                Some(url) => row.on_click(open(url)).into_any_element(),
                None => row.into_any_element(),
            }
        })
        .collect();
    let more = (!show_all && failing.len() > 3).then(|| {
        let key = card_key.clone();
        div()
            .id("live-checks-all")
            .text_size(px(12.))
            .text_color(color(&theme.accent))
            .hover(|d| d.underline())
            .child(SharedString::from(format!(
                "Show all {} failures",
                failing.len()
            )))
            .on_click(cx.listener(move |_, _: &gpui::ClickEvent, _, cx| {
                SHOW_ALL.with_borrow_mut(|s| s.insert(key.clone()));
                cx.notify();
            }))
    });
    let checks = preview::checks_line(pr).map(|(symbol, tone, text)| {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(checks_bar(
                &pr.checks,
                &colors,
                bay_new_tab::motion::reduced(cx),
            ))
            .child(status_line(symbol, tint(tone, &colors, theme), text, theme))
            .children(failing_rows)
            .children(more)
    });
    let conflict = (pr.mergeable == Mergeable::Conflicting).then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                status_line(
                    "exclamationmark.triangle.fill",
                    colors.conflict,
                    "This branch has conflicts".into(),
                    theme,
                )
                .flex_1(),
            )
            .child(
                link_button("live-resolve".into(), "Resolve Conflicts", theme)
                    .on_click(open(format!("{}/conflicts", item.url))),
            )
    });
    let review = preview::review_line(pr, item.section)
        .map(|(symbol, tone, text)| status_line(symbol, tint(tone, &colors, theme), text, theme));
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
        div()
            .flex()
            .text_size(px(11.5))
            .text_color(color(&theme.text_secondary))
            .child(
                div()
                    .text_color(colors.success)
                    .child(SharedString::from(format!("+{}", pr.additions))),
            )
            .child(
                div()
                    .ml(px(4.))
                    .text_color(colors.failure)
                    .child(SharedString::from(format!("−{}", pr.deletions))),
            )
            .child(SharedString::from(preview::files_text(pr)))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(9.))
        .line_height(gpui::relative(1.2))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(avatar(&pr.author, pr.author_avatar.as_deref(), theme, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(pr.author.clone())),
                        )
                        .child(
                            div().min_w_0().overflow_hidden().text_ellipsis().child(
                                SharedString::from(format!(" · {} #{}", pr.repo, pr.number)),
                            ),
                        ),
                )
                .when(pr.draft, |d| {
                    d.child(
                        div()
                            .h(px(17.))
                            .px(px(7.))
                            .rounded(px(8.5))
                            .border(px(0.5))
                            .border_color(colors.draft)
                            .flex()
                            .items_center()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(colors.draft)
                            .child("Draft"),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(13.5))
                .line_height(px(18.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_primary))
                .line_clamp(3)
                .child(SharedString::from(item.title.clone())),
        )
        .children(checks)
        .children(conflict)
        .children(review)
        .child(div().h(px(0.5)).bg(color(&theme.divider)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .id("live-comments")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            Icon::new("bubble.left")
                                .size(10.5)
                                .color(color(&theme.text_secondary)),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(color(&theme.text_secondary))
                                .child(SharedString::from(preview::comments_text(pr))),
                        )
                        .on_click(open_item),
                )
                .child(div().flex_1())
                .children(diff),
        )
        .into_any_element()
}

fn document<W: LiveWindow>(
    view: &W,
    theme: &Theme,
    item: &LiveItem,
    cx: &mut Context<W>,
) -> AnyElement {
    let icon = site_icon(
        &view.live_host(),
        &item.url,
        item.icon.as_deref(),
        theme,
        16.,
        cx,
    );
    let line = |text: String| {
        div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(12.))
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(text))
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .line_height(gpui::relative(1.2))
        .child(
            div().flex().items_center().gap(px(8.)).child(icon).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.5))
                    .line_height(px(18.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .line_clamp(2)
                    .child(SharedString::from(item.title.clone())),
            ),
        )
        .child(line(preview::doc_place(item)))
        .children(preview::doc_edited(item, super::now()).map(line))
        .into_any_element()
}
