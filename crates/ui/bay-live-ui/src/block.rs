//! A live folder's block in the sidebar (sidebar/LiveFolderBlock.tsx): its header (the source's icon, the name, the
//! error, the unread pip and count while collapsed, Refresh on hover), section titles, item rows with their unread
//! pip, stack position and badge, stacks, Show More, the note when it has nothing, its stray tabs, and the completed
//! footer. Each row stands at its place in bay_live::rows' layout.

use std::cell::Cell;
use std::time::Duration;

use bay_live::github::pr_badge;
use bay_live::rows::{BORDER, BlockRow, PAD, PlacedRow, STACK_INDENT};
use bay_live::store::FolderPatch;
use bay_live::{CompletionState, FolderState, LiveItem};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Entity, MouseButton, Rgba, SharedString, div, img, prelude::*, px, rgba,
};

use super::{read, with};
use crate::Host;
use bay_host::HostExt;
use std::rc::Rc;

/// The live folders' colours (components/activity/colors.ts).
pub struct LiveColors {
    pub success: Rgba,
    pub failure: Rgba,
    pub pending: Rgba,
    pub merged: Rgba,
    pub draft: Rgba,
    pub conflict: Rgba,
    pub pip: Rgba,
    pub ci_track: Rgba,
    pub chip: Rgba,
}

pub fn live_colors(dark: bool) -> LiveColors {
    if dark {
        LiveColors {
            success: color("#3FB950"),
            failure: color("#F85149"),
            pending: color("#D29922"),
            merged: color("#A371F7"),
            draft: color("#8B949E"),
            conflict: color("#DB6D28"),
            pip: color("#4C8DF6"),
            ci_track: rgba(0xffffff1a),
            chip: rgba(0xffffff1a),
        }
    } else {
        LiveColors {
            success: color("#1A7F37"),
            failure: color("#CF222E"),
            pending: color("#9A6700"),
            merged: color("#8250DF"),
            draft: color("#6E7781"),
            conflict: color("#BC4C00"),
            pip: color("#0969DA"),
            ci_track: rgba(0x00000014),
            chip: rgba(0x0000000f),
        }
    }
}

impl LiveColors {
    pub fn named(&self, name: &str) -> Rgba {
        match name {
            "success" => self.success,
            "failure" => self.failure,
            "pending" => self.pending,
            "merged" => self.merged,
            "draft" => self.draft,
            "conflict" => self.conflict,
            _ => self.pip,
        }
    }
}

/// The group block's own colours (sidebar/tokens.ts): its fill, rim, title, header hover and count pill.
struct Tokens {
    fill: Rgba,
    stroke: Rgba,
    title: Rgba,
    header_hover: Rgba,
    count_pill: Rgba,
}

fn tokens(dark: bool) -> Tokens {
    if dark {
        Tokens {
            fill: rgba(0xffffff1a),
            stroke: rgba(0xffffff1a),
            title: rgba(0xffffffff),
            header_hover: rgba(0xffffff1f),
            count_pill: rgba(0xffffff26),
        }
    } else {
        Tokens {
            fill: rgba(0x0000000d),
            stroke: rgba(0x0000001a),
            title: rgba(0x000000d9),
            header_hover: rgba(0xffffff66),
            count_pill: rgba(0x00000026),
        }
    }
}

/// A completed item's mark and colour (COMPLETION_GLYPH).
pub fn completion_glyph(state: CompletionState) -> (&'static str, &'static str, &'static str) {
    match state {
        CompletionState::Merged => ("checkmark.circle.fill", "merged", "Merged"),
        CompletionState::Reviewed => ("checkmark.circle.fill", "success", "Reviewed"),
        CompletionState::Closed => ("xmark.circle.fill", "draft", "Closed"),
    }
}

/// What the block needs from its row's context.
pub type RowHover = Rc<dyn Fn(String, f32, bool, &mut App)>;

pub struct BlockContext {
    pub hover: RowHover,
    pub host: Host,
    pub window_id: String,
    pub theme: Theme,
    /// The block's top in the list, for the hover card's place.
    pub row_y: f32,
    pub keyboard_row: Option<String>,
    /// Its header's field while it's renamed.
    pub rename_field: Option<Entity<bay_widgets::text_input::TextInput>>,
    /// The rows of its stray tabs, drawn as tab rows.
    pub strays: Vec<(String, AnyElement)>,
}

thread_local! {
    /// The completed footer's hover: the count that ends a pending close.
    static FOOTER_TICKET: Cell<u64> = const { Cell::new(0) };
}

fn footer_hover(folder_id: &str, hovered: bool, cx: &mut App) {
    let ticket = FOOTER_TICKET.get() + 1;
    FOOTER_TICKET.set(ticket);
    if hovered {
        with(|m| m.completed_open.insert(folder_id.to_owned()));
        cx.refresh_windows();
        return;
    }
    let folder = folder_id.to_owned();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        if FOOTER_TICKET.get() == ticket {
            with(|m| m.completed_open.remove(&folder));
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// A site's icon or a folder's own (TabIcon): a symbol, an emoji, a picture's address, else the site's favicon.
pub fn site_icon(
    host: &Host,
    site: &str,
    icon: Option<&str>,
    theme: &Theme,
    size: f32,
    cx: &mut App,
) -> AnyElement {
    if let Some(icon) = icon.filter(|i| !i.starts_with("http")) {
        return bay_widgets::space_glyph(Some(icon), "", size, theme);
    }
    let picture = icon.filter(|i| i.starts_with("http"));
    match host.profile_icon("", site, picture, cx) {
        Some(image) => img(image).size(px(size)).rounded(px(3.)).into_any_element(),
        None => Icon::new("globe")
            .size(size - 2.)
            .color(color(&theme.icon))
            .into_any_element(),
    }
}

fn label(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text.into())
}

fn pill(count: usize, height: f32, fill: Rgba, theme: &Theme) -> gpui::Div {
    div()
        .min_w(px(height + 2.))
        .h(px(height))
        .px(px(if height > 17. { 6. } else { 5. }))
        .rounded(px(height / 2.))
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(if height > 17. { 11. } else { 10. }))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_tab))
        .child(SharedString::from(count.to_string()))
}

/// The block for `folder_id` at row `r`.
pub fn render(ctx: BlockContext, height: f32, folder_id: &str, cx: &mut App) -> AnyElement {
    let layout = {
        let b = ctx.host.store(cx);
        super::block_of(b, &ctx.window_id, None, folder_id)
    };
    let t = tokens(ctx.theme.dark);
    let mut strays = ctx
        .strays
        .into_iter()
        .collect::<std::collections::HashMap<_, _>>();
    let ctx = BlockContext {
        strays: Vec::new(),
        ..ctx
    };
    let rows: Vec<AnyElement> = layout
        .rows
        .iter()
        .map(|placed| {
            let body = match &placed.row {
                BlockRow::Stray(tab) => strays
                    .remove(tab)
                    .unwrap_or_else(|| div().into_any_element()),
                row => row_body(&ctx, folder_id, placed, row, cx),
            };
            div()
                .absolute()
                .top(px((placed.y - BORDER) as f32))
                .left(px(PAD as f32))
                .right(px(PAD as f32))
                .h(px(placed.height as f32))
                .overflow_hidden()
                .opacity(super::motion::opacity(
                    &ctx.window_id,
                    folder_id,
                    &placed.row,
                ))
                .when(
                    ctx.keyboard_row.is_some()
                        && ctx.keyboard_row == super::keyboard::row_key(folder_id, &placed.row),
                    |row| row.rounded(px(8.)).bg(color(&ctx.theme.tab_hover)),
                )
                .child(body)
                .into_any_element()
        })
        .collect();
    div()
        .id(SharedString::from(format!("live-block:{folder_id}")))
        .relative()
        .w_full()
        .h(px(height))
        .rounded(px(12.))
        .bg(t.fill)
        .border(px(BORDER as f32))
        .border_color(t.stroke)
        .overflow_hidden()
        .children(rows)
        .into_any_element()
}

fn row_body(
    ctx: &BlockContext,
    folder_id: &str,
    placed: &PlacedRow,
    row: &BlockRow,
    cx: &mut App,
) -> AnyElement {
    match row {
        BlockRow::Header => header(ctx, folder_id, cx),
        BlockRow::Section(title) => div()
            .h_full()
            .flex()
            .flex_col()
            .justify_end()
            .pl(px(9.))
            .pb(px(2.))
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color(&ctx.theme.text_secondary))
            .child(*title)
            .into_any_element(),
        BlockRow::Item { item, stack } => item_row(
            ctx,
            folder_id,
            item,
            if stack.is_some() { STACK_INDENT } else { 0. } as f32,
            placed.y as f32,
            cx,
        ),
        BlockRow::Stack {
            id,
            repo,
            count,
            collapsed,
        } => stack_row(ctx, id, repo, *count, *collapsed),
        BlockRow::More { section, count } => more_row(ctx, folder_id, section, *count),
        BlockRow::Note => note(ctx, folder_id),
        BlockRow::Completed { count, .. } => completed_footer(ctx, folder_id, *count),
        BlockRow::CompletedItem(c) => completed_row(ctx, folder_id, c),
        BlockRow::Stray(_) => div().into_any_element(),
    }
}

fn header(ctx: &BlockContext, folder_id: &str, cx: &mut App) -> AnyElement {
    let theme = &ctx.theme;
    let t = tokens(theme.dark);
    let colors = live_colors(theme.dark);
    let Some((folder, count, unread, status)) = read(|s| {
        let f = s.folders.get(folder_id)?.clone();
        Some((
            f,
            s.items_of(folder_id).len(),
            s.unread.get(folder_id).is_some_and(|u| !u.is_empty()),
            s.status.get(folder_id).cloned(),
        ))
    }) else {
        return div().into_any_element();
    };
    let updating = status
        .as_ref()
        .is_some_and(|s| matches!(s.state, FolderState::Updating | FolderState::Initializing));
    let tip = read(|s| bay_live::refresh::status_text(s, folder_id, super::now()));
    let site =
        bay_live::sources::source_info(folder.sources.first().map_or("github", String::as_str))
            .site;
    let feed = folder.kind == bay_live::FolderKind::Feed;
    let paused = folder.feed_paused();
    let icon = folder.icon.clone().or_else(|| {
        if feed {
            return Some("symbol:dot.radiowaves.left.and.right".into());
        }
        (folder.sources.len() > 1 && folder.kind == bay_live::FolderKind::Documents)
            .then(|| "symbol:doc.text".to_owned())
    });
    let leading = site_icon(&ctx.host, &site, icon.as_deref(), theme, 16., cx);
    let error = status.and_then(|s| s.error);
    let (toggle_id, collapsed) = (folder_id.to_owned(), folder.collapsed);
    let (menu_host, menu_window, menu_folder) = (
        ctx.host.clone(),
        ctx.window_id.clone(),
        folder_id.to_owned(),
    );
    let refresh_folder = folder_id.to_owned();
    let settings_host = ctx.host.clone();
    let refresh_button = div()
        .id(SharedString::from(format!("live-refresh:{folder_id}")))
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(|d| d.bg(color(&theme.toolbar_hover)))
        .tooltip(bay_widgets::tooltip(tip.clone()))
        .child(
            Icon::new(if paused { "play" } else { "arrow.clockwise" })
                .size(10.)
                .weight(600)
                .color(color(&theme.text_secondary)),
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            if paused {
                super::feeds::pause(&refresh_folder, false, cx);
            } else if feed {
                super::feeds::refresh(&refresh_folder, true, cx);
            } else {
                super::refresh_folder(&refresh_folder, cx);
            }
        });
    let trailing: AnyElement = if updating {
        div()
            .id(SharedString::from(format!("live-updating:{folder_id}")))
            .size(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .tooltip(bay_widgets::tooltip(tip))
            .child(
                Icon::new("arrow.clockwise")
                    .spinning()
                    .size(10.)
                    .weight(600)
                    .color(color(&theme.text_secondary)),
            )
            .into_any_element()
    } else {
        div()
            .relative()
            .flex()
            .items_center()
            .justify_end()
            .min_w(px(22.))
            .h(px(22.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .mr(px(2.))
                    .group_hover("live-header", |d| d.invisible())
                    .when(collapsed && unread, |d| {
                        d.child(div().size(px(7.)).rounded(px(3.5)).bg(colors.pip))
                    })
                    .when(collapsed, |d| {
                        d.child(pill(count, 18., t.count_pill, theme))
                    }),
            )
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .invisible()
                    .group_hover("live-header", |d| d.visible())
                    .child(refresh_button),
            )
            .into_any_element()
    };
    let name: AnyElement = match &ctx.rename_field {
        Some(field) => div()
            .flex_1()
            .ml(px(5.))
            .key_context("RenameField")
            .child(field.clone())
            .into_any_element(),
        None => label(if paused {
            format!("{} · Paused", folder.name)
        } else {
            folder.name.clone()
        })
        .ml(px(5.))
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(t.title)
        .into_any_element(),
    };
    div()
        .id(SharedString::from(format!("live-header:{folder_id}")))
        .group("live-header")
        .h_full()
        .w_full()
        .pl(px(9.))
        .pr(px(6. - PAD as f32))
        .flex()
        .items_center()
        .rounded(px(10.))
        .hover(|d| d.bg(t.header_hover))
        .active(|d| d.bg(color(&theme.tab_pressed)))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(format!(
            "{}, {}",
            folder.name,
            if collapsed { "collapsed" } else { "expanded" }
        )))
        .child(leading)
        .child(name)
        .when_some(error, |d, error| {
            d.child(
                div()
                    .id(SharedString::from(format!("live-error:{folder_id}")))
                    .size(px(18.))
                    .mr(px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(bay_widgets::tooltip(bay_live::refresh::error_text(
                        error.kind,
                        &error.source,
                    )))
                    .child(
                        Icon::new("exclamationmark.triangle.fill")
                            .size(10.)
                            .color(colors.pending),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        if feed {
                            return;
                        }
                        settings_host.open_settings(Some("liveFolders"), None, cx);
                    }),
            )
        })
        .child(trailing)
        .on_click(move |_, _, cx| {
            super::update_folder(
                &toggle_id,
                FolderPatch {
                    collapsed: Some(!collapsed),
                    ..Default::default()
                },
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            super::menus::folder_menu(&menu_host, &menu_window, &menu_folder, cx);
        })
        .into_any_element()
}

fn item_icon(
    ctx: &BlockContext,
    item: &LiveItem,
    completion: Option<CompletionState>,
    cx: &mut App,
) -> AnyElement {
    let colors = live_colors(ctx.theme.dark);
    if let Some(state) = completion {
        let (symbol, tone, _) = completion_glyph(state);
        return Icon::new(symbol)
            .size(14.)
            .weight(600)
            .color(colors.named(tone))
            .into_any_element();
    }
    if let Some(pr) = &item.pr {
        return Icon::new("arrow.triangle.pull")
            .size(12.)
            .weight(600)
            .color(if pr.draft {
                colors.draft
            } else {
                colors.success
            })
            .into_any_element();
    }
    let site = if item.source == "confluence" && item.icon.is_none() {
        bay_live::sources::source_info("confluence")
            .site
            .into_owned()
    } else {
        item.url.clone()
    };
    site_icon(&ctx.host, &site, item.icon.as_deref(), &ctx.theme, 16., cx)
}

fn trailing(
    ctx: &BlockContext,
    item: &LiveItem,
    completion: Option<CompletionState>,
) -> AnyElement {
    let theme = &ctx.theme;
    let colors = live_colors(theme.dark);
    if let Some(state) = completion {
        let (_, tone, text) = completion_glyph(state);
        return div()
            .mr(px(4.))
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(colors.named(tone))
            .child(text)
            .into_any_element();
    }
    let Some(badge) = item.pr.as_ref().and_then(pr_badge) else {
        return div().into_any_element();
    };
    let (symbol, tone, tip) = badge.spec();
    let mark: AnyElement = match symbol {
        Some(symbol) => Icon::new(symbol)
            .size(11.)
            .weight(600)
            .color(colors.named(tone))
            .into_any_element(),
        None => div()
            .size(px(7.))
            .rounded(px(3.5))
            .bg(colors.named(tone))
            .border(px(0.5))
            .border_color(if theme.dark {
                rgba(0x0000004d)
            } else {
                rgba(0x0000001a)
            })
            .into_any_element(),
    };
    div()
        .id(SharedString::from(format!("badge:{}", item.id)))
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(bay_widgets::tooltip(tip))
        .child(mark)
        .into_any_element()
}

fn item_row(
    ctx: &BlockContext,
    folder_id: &str,
    item: &LiveItem,
    indent: f32,
    y: f32,
    cx: &mut App,
) -> AnyElement {
    let theme = &ctx.theme;
    let colors = live_colors(theme.dark);
    let (tab, active) = {
        let b = ctx.host.store(cx);
        let tab = super::item_tab(b, &ctx.window_id, folder_id, &item.id);
        let active = tab.is_some() && b.active_tab_id(&ctx.window_id, None) == tab;
        (tab, active)
    };
    let (unread, completion) = read(|s| {
        let completion = s
            .completing
            .get(folder_id)
            .is_some_and(|c| c.contains(&item.id))
            .then(|| {
                s.completed
                    .get(folder_id)
                    .and_then(|c| c.iter().find(|c| c.item.id == item.id))
                    .map_or(CompletionState::Merged, |c| c.state)
            });
        (s.is_unread(folder_id, &item.id), completion)
    });
    let key = format!("{folder_id}|{}", item.id);
    let icon = item_icon(ctx, item, completion, cx);
    let (open_host, open_window, open_folder, open_item) = (
        ctx.host.clone(),
        ctx.window_id.clone(),
        folder_id.to_owned(),
        item.clone(),
    );
    let (menu_host, menu_window, menu_folder, menu_item, menu_tab) = (
        ctx.host.clone(),
        ctx.window_id.clone(),
        folder_id.to_owned(),
        item.clone(),
        tab.clone(),
    );
    let hover = ctx.hover.clone();
    let hover_key = key.clone();
    let row_y = ctx.row_y + y;
    let close = tab.clone().filter(|_| completion.is_none()).map(|tab| {
        let host = ctx.host.clone();
        div()
            .id(SharedString::from(format!("live-close:{key}")))
            .absolute()
            .right_0()
            .top_0()
            .size(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .invisible()
            .group_hover("live-item", |d| d.visible())
            .hover(|d| d.bg(color(&theme.toolbar_hover)))
            .tooltip(bay_widgets::tooltip(bay_widgets::tokens::hint(
                "Close Tab (⌘W)",
                "Close Tab (Ctrl+W)",
            )))
            .child(
                Icon::new("xmark")
                    .size(10.)
                    .weight(600)
                    .color(color(&theme.icon)),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let tab = tab.clone();
                host.edit(cx, |b| b.close_tab(&tab));
            })
    });
    let has_close = close.is_some();
    div()
        .id(SharedString::from(format!("live-item:{key}")))
        .group("live-item")
        .relative()
        .h_full()
        .w_full()
        .pl(px(9. + indent))
        .pr(px(6.))
        .flex()
        .items_center()
        .rounded(px(10.))
        .text_size(px(13.))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(item.title.clone()))
        .when(active, |d| {
            d.bg(color(&theme.tab_selected))
                .border(px(1.))
                .border_color(color(&theme.tab_selected_border[0]))
                .shadow_sm()
        })
        .when(!active, |d| {
            d.hover(|d| d.bg(color(&theme.tab_hover)))
                .active(|d| d.bg(color(&theme.tab_pressed)))
        })
        .when(unread, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(2. + indent))
                    .size(px(5.))
                    .rounded(px(2.5))
                    .bg(colors.pip),
            )
        })
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .child(
            label(item.title.clone())
                .ml(px(5.))
                .when(unread, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                .text_color(color(if active {
                    &theme.tab_selected_text
                } else if completion.is_some() {
                    &theme.text_secondary
                } else {
                    &theme.text_tab
                })),
        )
        .when_some(
            item.pr
                .as_ref()
                .and_then(|p| p.stack.as_ref())
                .map(|s| s.position),
            |d, position| {
                d.child(
                    div()
                        .ml(px(4.))
                        .min_w(px(16.))
                        .h(px(16.))
                        .px(px(4.))
                        .rounded(px(5.))
                        .bg(colors.chip)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(position.to_string())),
                )
            },
        )
        .child(
            div()
                .relative()
                .min_w(px(22.))
                .h(px(22.))
                .flex()
                .items_center()
                .justify_end()
                .child(
                    div()
                        .when(has_close, |d| d.group_hover("live-item", |d| d.invisible()))
                        .child(trailing(ctx, item, completion)),
                )
                .children(close),
        )
        .when(completion.is_none(), |d| {
            d.on_hover(move |hovered, _, cx| {
                let key = hover_key.clone();
                hover(key, row_y, *hovered, cx);
            })
        })
        .on_click(move |event, _, cx| {
            let background = event.modifiers().platform;
            super::open_item(
                &open_host,
                &open_window,
                &open_folder,
                &open_item,
                background,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            super::menus::item_menu(
                &menu_host,
                &menu_window,
                &menu_folder,
                &menu_item,
                menu_tab.as_deref(),
                cx,
            );
        })
        .into_any_element()
}

fn small_row(id: String, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .h_full()
        .w_full()
        .pl(px(9.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .text_size(px(12.))
        .text_color(color(&theme.text_secondary))
}

fn stack_row(
    ctx: &BlockContext,
    id: &str,
    repo: &str,
    count: usize,
    collapsed: bool,
) -> AnyElement {
    let theme = &ctx.theme;
    let t = tokens(theme.dark);
    let name = repo.split('/').nth(1).unwrap_or(repo).to_owned();
    let stack = id.to_owned();
    small_row(format!("live-stack:{id}"), theme)
        .pr(px(8.))
        .hover(|d| d.bg(color(&theme.row_hover)))
        .role(gpui::Role::Button)
        .aria_label(if collapsed {
            "Expand pull request stack"
        } else {
            "Collapse pull request stack"
        })
        .child(
            Icon::new("square.stack.3d.up")
                .size(11.)
                .color(color(&theme.text_secondary)),
        )
        .child(
            label(format!("{name} stack"))
                .ml(px(5.))
                .font_weight(gpui::FontWeight::MEDIUM),
        )
        .child(pill(count, 16., t.count_pill, theme).mr(px(4.)))
        .child(
            Icon::new(if collapsed {
                "chevron.right"
            } else {
                "chevron.down"
            })
            .size(9.)
            .weight(600)
            .color(color(&theme.text_secondary)),
        )
        .on_click(move |_, _, cx| {
            super::change(cx, |s| {
                s.expanded_stacks.insert(stack.clone(), collapsed);
            });
        })
        .into_any_element()
}

fn more_row(ctx: &BlockContext, folder_id: &str, section: &str, count: usize) -> AnyElement {
    let theme = &ctx.theme;
    let key = format!("{folder_id}:{section}");
    small_row(format!("live-more:{key}"), theme)
        .hover(|d| d.bg(color(&theme.row_hover)))
        .role(gpui::Role::Button)
        .child(
            Icon::new("ellipsis")
                .size(11.)
                .color(color(&theme.text_secondary)),
        )
        .child(
            div()
                .ml(px(5.))
                .child(SharedString::from(format!("Show {count} More"))),
        )
        .on_click(move |_, _, cx| {
            super::change(cx, |s| {
                s.show_all.insert(key.clone(), true);
            });
        })
        .into_any_element()
}

fn note(ctx: &BlockContext, folder_id: &str) -> AnyElement {
    let theme = &ctx.theme;
    let colors = live_colors(theme.dark);
    let (status, kind) = read(|s| {
        (
            s.status.get(folder_id).cloned(),
            s.folders.get(folder_id).map(|f| f.kind),
        )
    });
    let loading = status.as_ref().is_none_or(|s| {
        s.state == FolderState::Initializing
            || (s.state == FolderState::Updating && s.last_fetch.is_none())
    });
    let error = status.and_then(|s| s.error);
    let feed = kind == Some(bay_live::FolderKind::Feed);
    let (text, symbol) = if feed && read(|s| s.folders[folder_id].feed_paused()) {
        ("Refresh paused".to_owned(), None)
    } else if loading {
        ("Loading…".to_owned(), Some("arrow.triangle.2.circlepath"))
    } else if let Some(error) = &error {
        (
            bay_live::refresh::error_text(error.kind, &error.source),
            Some("exclamationmark.triangle.fill"),
        )
    } else if kind == Some(bay_live::FolderKind::PullRequests) {
        ("No open pull requests".to_owned(), None)
    } else {
        (
            if feed {
                "No feed entries"
            } else {
                "No recent documents"
            }
            .to_owned(),
            None,
        )
    };
    let host = ctx.host.clone();
    small_row(format!("live-note:{folder_id}"), theme)
        .pr(px(6.))
        .gap(px(6.))
        .when(error.is_some() && !feed, |d| {
            d.hover(|d| d.bg(color(&theme.row_hover)))
                .on_click(move |_, _, cx| host.open_settings(Some("liveFolders"), None, cx))
        })
        .when_some(symbol, |d, symbol| {
            d.child(Icon::new(symbol).size(10.).color(if loading {
                color(&theme.text_secondary)
            } else {
                colors.pending
            }))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .line_clamp(2)
                .child(SharedString::from(text)),
        )
        .into_any_element()
}

fn completed_footer(ctx: &BlockContext, folder_id: &str, count: usize) -> AnyElement {
    let theme = &ctx.theme;
    let open = with(|m| m.completed_open.contains(folder_id)) == Some(true);
    let folder = folder_id.to_owned();
    small_row(format!("live-completed:{folder_id}"), theme)
        .when(open, |d| d.bg(color(&theme.row_hover)))
        .child(
            Icon::new("checkmark.circle")
                .size(11.)
                .color(color(&theme.text_secondary)),
        )
        .child(
            div()
                .ml(px(5.))
                .child(SharedString::from(format!("{count} Completed"))),
        )
        .on_hover(move |hovered, _, cx| footer_hover(&folder, *hovered, cx))
        .into_any_element()
}

fn completed_row(ctx: &BlockContext, folder_id: &str, c: &bay_live::CompletedItem) -> AnyElement {
    let theme = &ctx.theme;
    let colors = live_colors(theme.dark);
    let (symbol, tone, _) = completion_glyph(c.state);
    let (host, window, folder, item) = (
        ctx.host.clone(),
        ctx.window_id.clone(),
        folder_id.to_owned(),
        c.item.clone(),
    );
    let hover_folder = folder_id.to_owned();
    small_row(format!("live-done:{folder_id}|{}", c.item.id), theme)
        .pr(px(8.))
        .opacity(0.75)
        .active(|d| d.bg(color(&theme.tab_pressed)))
        .child(Icon::new(symbol).size(12.).color(colors.named(tone)))
        .child(label(c.item.title.clone()).ml(px(5.)).text_size(px(12.5)))
        .on_hover(move |hovered, _, cx| footer_hover(&hover_folder, *hovered, cx))
        .on_click(move |_, _, cx| super::open_item(&host, &window, &folder, &item, false, cx))
        .into_any_element()
}
