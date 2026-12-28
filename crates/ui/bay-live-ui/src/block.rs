//! A live folder's block in the sidebar (sidebar/LiveFolderBlock.tsx): its header (the source's icon, the name, the
//! error, the unread pip and count while collapsed, Refresh on hover), section titles, item rows with their unread
//! pip, stack position and badge, stacks, Show More, the note when it has nothing, its stray tabs, and the completed
//! footer. Each row stands at its place in bay_live::rows' layout.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use bay_live::github::pr_badge;
use bay_live::rows::{BORDER, BlockRow, PAD, PlacedRow, STACK_INDENT};
use bay_live::store::FolderPatch;
use bay_live::{CompletionState, FolderState, LiveItem};
use bay_runtime::sidebar;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{IconButton, IconButtonSize, Spinner, ink, raised, text, typed_larger};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Div, Entity, MouseButton, SharedString, Stateful, div, img, prelude::*, px,
};

use super::{read, with};
use crate::Host;
use bay_host::HostExt;
use std::rc::Rc;

pub use crate::artwork::{LiveColors, live_colors};

/// How far the block's rows are in from the sidebar's other rows.
pub const INSET: f32 = (PAD + BORDER) as f32;
/// Where a row's icon starts and its end's control stops, in line with the other rows'.
const LEAD: f32 = sidebar::LEAD - INSET;
const TRAIL: f32 = sidebar::TRAIL - INSET;
/// The box a row's icon is in.
const ICON: f32 = 16.;
/// The box a row's mark or button has at its end.
const SLOT: f32 = IconButtonSize::Small.side();
/// The unread pip.
const PIP: f32 = 5.;
/// How much of the shown row's card there is on a light glass frame.
const ON_GLASS: f32 = 0.85;
/// How thick the outline of the row the keyboard is on is.
const OUTLINE: f32 = 2.;

/// A completed item's mark and colour (COMPLETION_GLYPH).
pub fn completion_glyph(state: CompletionState) -> (&'static str, &'static str, &'static str) {
    match state {
        CompletionState::Merged => ("checkmark.circle.fill", "merged", "Merged"),
        CompletionState::Reviewed => ("checkmark.circle.fill", "success", "Reviewed"),
        CompletionState::Closed => ("xmark.circle.fill", "draft", "Closed"),
    }
}

/// The look of the shown tab's row.
#[derive(Clone, Copy)]
pub struct SelectedRow {
    pub fill: gpui::Rgba,
    pub edge: gpui::Rgba,
    pub text: gpui::Rgba,
    /// A mod's stripe along its leading edge.
    stripe: Option<gpui::Rgba>,
}

impl SelectedRow {
    /// Where the stripe is: clear of the outline of the row the keyboard is on, and before its icon.
    const STRIPE_LEFT: f32 = 3.;
    const STRIPE_WIDTH: f32 = 3.;
    const STRIPE_INSET: f32 = 7.;

    /// A light card in light, white on a frame of any color and a little clear on glass; a wash of `frame`'s own text
    /// in dark.
    pub fn new(theme: &Theme, frame: &Roles) -> Self {
        if theme.dark {
            return Self {
                fill: ink(frame.selected),
                edge: ink(frame.control_edge),
                text: ink(frame.text),
                stripe: None,
            };
        }
        let panel = theme.roles(Ground::Panel);
        let (fill, edge) = if frame.shine.is_some() {
            let clear = bay_theme::Rgba {
                a: ON_GLASS,
                ..panel.field
            };
            (clear, frame.control_edge)
        } else {
            (panel.field, panel.field_edge)
        };
        Self {
            fill: ink(fill),
            edge: ink(edge),
            text: ink(panel.text),
            stripe: None,
        }
    }

    /// With the stripe of a mod that asks for one, which shows on the row's fill whatever the space's color.
    pub fn striped(mut self, on: bool, frame: &Roles) -> Self {
        let read = |c: gpui::Rgba| bay_theme::Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        };
        self.stripe = on.then(|| ink(frame.accent_on(read(self.fill), read(self.text))));
        self
    }

    pub fn stripe(&self) -> Option<Div> {
        Some(
            div()
                .absolute()
                .left(px(Self::STRIPE_LEFT))
                .top(px(Self::STRIPE_INSET))
                .bottom(px(Self::STRIPE_INSET))
                .w(px(Self::STRIPE_WIDTH))
                .rounded_full()
                .bg(self.stripe?)
                .pointer_events_none(),
        )
    }

    /// How thick its edge is.
    pub fn border(roles: &Roles) -> f32 {
        if roles.contrast { 1. } else { 0.5 }
    }
}

/// What the block needs from its row's context.
pub type RowHover = Rc<dyn Fn(String, f32, bool, &mut App)>;

pub struct BlockContext {
    pub hover: RowHover,
    pub host: Host,
    pub window_id: String,
    pub theme: Theme,
    /// The sidebar's colors, and its shown row's look.
    pub roles: Roles,
    pub selected: SelectedRow,
    /// The block's top in the list, for the hover card's place.
    pub row_y: f32,
    pub keyboard_row: Option<String>,
    /// Its header's field while it's renamed.
    pub rename_field: Option<Entity<bay_widgets::text_input::TextInput>>,
    /// The rows of its stray tabs, drawn as tab rows.
    pub strays: Vec<(String, AnyElement)>,
    /// Points a mod adds to the names' size.
    pub text_step: f32,
}

/// What a row is drawn with.
#[derive(Clone, Copy)]
struct Look<'a> {
    roles: &'a Roles,
    colors: &'a LiveColors,
    /// The sidebar's keyboard is on it.
    keyboard: bool,
}

thread_local! {
    static CLOSING: RefCell<HashMap<String, gpui::Task<()>>> = RefCell::default();
}

fn footer_hover(folder_id: &str, hovered: bool, cx: &mut App) {
    CLOSING.with_borrow_mut(|tasks| tasks.remove(folder_id));
    if hovered {
        with(|m| m.completed_open.insert(folder_id.to_owned()));
        cx.refresh_windows();
        return;
    }
    let folder = folder_id.to_owned();
    let task = cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        with(|m| m.completed_open.remove(&folder));
        CLOSING.with_borrow_mut(|tasks| tasks.remove(&folder));
        cx.update(|cx| cx.refresh_windows());
    });
    CLOSING.with_borrow_mut(|tasks| tasks.insert(folder_id.into(), task));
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
        Some(image) => img(image)
            .size(px(size))
            .rounded(px(corner::MARK))
            .into_any_element(),
        None => Icon::new("globe")
            .size(size - 2.)
            .color(color(&theme.icon))
            .into_any_element(),
    }
}

/// The corner of what fills the block's width, inside its own.
fn row_corner() -> f32 {
    corner::nested(corner::CARD, PAD as f32)
}

/// A row's title, after its icon.
fn label(role: TextRole, text_step: f32, words: impl Into<SharedString>) -> Div {
    typed_larger(div(), role, text_step)
        .ml(px(sidebar::TITLE_GAP))
        .flex_1()
        .min_w_0()
        .truncate()
        .child(words.into())
}

/// How many something holds.
fn pill(count: usize, height: f32, roles: &Roles) -> Div {
    text(TextRole::Badge, roles.text_second, count.to_string())
        .min_w(px(height + space::HAIR))
        .h(px(height))
        .px(px(space::LABEL))
        .rounded(px(height / 2.))
        .bg(ink(roles.selected))
        .flex()
        .items_center()
        .justify_center()
}

/// A mark in the box a row has at its end, named `tip`.
fn mark(id: String, tip: impl Into<SharedString>, mark: impl IntoElement) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(SharedString::from(id))
        .flex_none()
        .size(px(SLOT))
        .flex()
        .items_center()
        .justify_center()
        .role(gpui::Role::Image)
        .aria_label(tip.clone())
        .tooltip(bay_widgets::tooltip(tip))
        .child(mark)
}

/// A button in a row: pressing it doesn't press the row.
fn in_row(button: IconButton) -> Div {
    div()
        .flex_none()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(button.size(IconButtonSize::Small))
}

/// What a row shows only while the pointer or the keyboard is on it.
fn on_hover(d: Div, group: &'static str, look: Look) -> Div {
    d.when(!look.keyboard, |d| {
        d.invisible().group_hover(group, |d| d.visible())
    })
}

/// What `on_hover`'s takes the place of.
fn off_hover(d: Div, group: &'static str, look: Look) -> Div {
    if look.keyboard {
        d.invisible()
    } else {
        d.group_hover(group, |d| d.invisible())
    }
}

/// The block for `folder_id` at row `r`.
pub fn render(ctx: BlockContext, height: f32, folder_id: &str, cx: &mut App) -> AnyElement {
    let layout = {
        let b = ctx.host.store(cx);
        super::block_of(b, &ctx.window_id, None, folder_id)
    };
    let roles = ctx.roles;
    let colors = live_colors(ctx.theme.dark);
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
            // A stray tab's row draws its own outline.
            let keyboard = ctx.keyboard_row.is_some()
                && !matches!(placed.row, BlockRow::Stray(_))
                && ctx.keyboard_row == super::keyboard::row_key(folder_id, &placed.row);
            let look = Look {
                roles: &roles,
                colors: &colors,
                keyboard,
            };
            let body = match &placed.row {
                BlockRow::Stray(tab) => strays
                    .remove(tab)
                    .unwrap_or_else(|| div().into_any_element()),
                row => row_body(&ctx, look, folder_id, placed, row, cx),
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
                .child(body)
                .when(keyboard, |row| {
                    row.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(row_corner()))
                            .border(px(OUTLINE))
                            .border_color(ink(roles.accent)),
                    )
                })
                .into_any_element()
        })
        .collect();
    div()
        .id(SharedString::from(format!("live-block:{folder_id}")))
        .relative()
        .w_full()
        .h(px(height))
        .rounded(px(corner::CARD))
        .bg(ink(roles.group))
        .border(px(BORDER as f32))
        .border_color(ink(roles.group_edge))
        .overflow_hidden()
        .children(rows)
        .into_any_element()
}

fn row_body(
    ctx: &BlockContext,
    look: Look,
    folder_id: &str,
    placed: &PlacedRow,
    row: &BlockRow,
    cx: &mut App,
) -> AnyElement {
    match row {
        BlockRow::Header => header(ctx, look, folder_id, cx),
        BlockRow::Section(title) => div()
            .h_full()
            .flex()
            .flex_col()
            .justify_end()
            .pl(px(LEAD))
            .pb(px(space::HAIR))
            .child(text(TextRole::Support, look.roles.text_second, *title))
            .into_any_element(),
        BlockRow::Item { item, stack } => item_row(
            ctx,
            look,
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
        } => stack_row(look, id, repo, *count, *collapsed),
        BlockRow::More { section, count } => more_row(look, folder_id, section, *count),
        BlockRow::Note => note(ctx, look, folder_id),
        BlockRow::Completed { count, .. } => completed_footer(look, folder_id, *count),
        BlockRow::CompletedItem(c) => completed_row(ctx, look, folder_id, c),
        BlockRow::Stray(_) => div().into_any_element(),
    }
}

/// A row that fills its place in the block. The sidebar's keyboard moves through them, so none is a stop of its own.
fn row(id: String, name: impl Into<SharedString>, look: Look) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .h_full()
        .w_full()
        .pl(px(LEAD))
        .pr(px(TRAIL))
        .flex()
        .items_center()
        .rounded(px(row_corner()))
        .role(gpui::Role::Button)
        .aria_label(name.into())
        .when(look.keyboard, |d| d.aria_active_descendant())
}

/// `row` as it takes a click.
fn pressed(d: Stateful<Div>, roles: &Roles) -> Stateful<Div> {
    let (hover, press) = (ink(roles.hovered), ink(roles.selected));
    d.hover(move |d| d.bg(hover)).active(move |d| d.bg(press))
}

fn header(ctx: &BlockContext, look: Look, folder_id: &str, cx: &mut App) -> AnyElement {
    const GROUP: &str = "live-header";
    let theme = &ctx.theme;
    let r = look.roles;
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
    let leading = site_icon(&ctx.host, &site, icon.as_deref(), theme, ICON, cx);
    let error = status.and_then(|s| s.error);
    let (toggle_id, collapsed) = (folder_id.to_owned(), folder.collapsed);
    let (menu_host, menu_window, menu_folder) = (
        ctx.host.clone(),
        ctx.window_id.clone(),
        folder_id.to_owned(),
    );
    let trailing: AnyElement = if updating {
        mark(
            format!("live-updating:{folder_id}"),
            tip,
            Spinner::new(r.text_second),
        )
        .into_any_element()
    } else {
        let refresh_folder = folder_id.to_owned();
        let (symbol, action) = if paused {
            ("play", "Resume Refresh")
        } else {
            ("arrow.clockwise", "Refresh")
        };
        let refresh = IconButton::new(
            SharedString::from(format!("live-refresh:{folder_id}")),
            symbol,
            format!("{action} · {tip}"),
            r,
        )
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
        div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .min_w(px(SLOT))
            .h(px(SLOT))
            .child(
                off_hover(div(), GROUP, look)
                    .flex()
                    .items_center()
                    .gap(px(space::TIGHT))
                    .mr(px(space::HAIR))
                    .when(collapsed && unread, |d| {
                        d.child(div().size(px(PIP)).rounded_full().bg(ink(r.accent)))
                    })
                    .when(collapsed, |d| d.child(pill(count, 18., r))),
            )
            .child(
                on_hover(in_row(refresh), GROUP, look)
                    .absolute()
                    .right_0()
                    .top_0(),
            )
            .into_any_element()
    };
    let name: AnyElement = match &ctx.rename_field {
        Some(field) => div()
            .flex_1()
            .ml(px(sidebar::TITLE_GAP))
            .key_context("RenameField")
            .child(field.clone())
            .into_any_element(),
        None => label(
            TextRole::Label,
            ctx.text_step,
            if paused {
                format!("{} · Paused", folder.name)
            } else {
                folder.name.clone()
            },
        )
        .text_color(ink(r.text))
        .into_any_element(),
    };
    let problem = error.map(|error| {
        let words = bay_live::refresh::error_text(error.kind, &error.source);
        let id = format!("live-error:{folder_id}");
        let symbol = "exclamationmark.triangle.fill";
        if feed {
            let icon = Icon::new(symbol)
                .size(TextRole::Support.size())
                .color(ink(r.problem));
            return mark(id, words, icon).into_any_element();
        }
        let host = ctx.host.clone();
        let warned = Roles {
            icon: r.problem,
            ..*r
        };
        in_row(
            IconButton::new(SharedString::from(id), symbol, words, &warned).on_click(
                move |_, _, cx| {
                    cx.stop_propagation();
                    host.open_settings(Some("liveFolders"), None, cx);
                },
            ),
        )
        .into_any_element()
    });
    let spoken = format!(
        "{}, {}",
        folder.name,
        if collapsed { "collapsed" } else { "expanded" }
    );
    pressed(
        row(format!("live-header:{folder_id}"), spoken, look),
        look.roles,
    )
    .group(GROUP)
    .child(leading)
    .child(name)
    .children(problem)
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
    look: Look,
    item: &LiveItem,
    completion: Option<CompletionState>,
    cx: &mut App,
) -> AnyElement {
    let colors = look.colors;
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
    site_icon(&ctx.host, &site, item.icon.as_deref(), &ctx.theme, ICON, cx)
}

/// What a row says at its end: how its item was completed, or what its pull request waits for.
fn trailing(look: Look, item: &LiveItem, completion: Option<CompletionState>) -> AnyElement {
    if let Some(state) = completion {
        let (_, _, words) = completion_glyph(state);
        return text(TextRole::Badge, look.roles.text_second, words)
            .mr(px(space::TIGHT))
            .into_any_element();
    }
    let Some(badge) = item.pr.as_ref().and_then(pr_badge) else {
        return div().into_any_element();
    };
    let (symbol, tone, tip) = badge.spec();
    let tint = look.colors.named(tone);
    let sign: AnyElement = match symbol {
        Some(symbol) => Icon::new(symbol)
            .size(11.)
            .weight(600)
            .color(tint)
            .into_any_element(),
        None => div()
            .size(px(7.))
            .rounded_full()
            .bg(tint)
            .into_any_element(),
    };
    mark(format!("badge:{}", item.id), tip, sign).into_any_element()
}

fn item_row(
    ctx: &BlockContext,
    look: Look,
    folder_id: &str,
    item: &LiveItem,
    indent: f32,
    y: f32,
    cx: &mut App,
) -> AnyElement {
    const GROUP: &str = "live-item";
    let r = look.roles;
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
    let icon = item_icon(ctx, look, item, completion, cx);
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
    let close = tab.filter(|_| completion.is_none()).map(|tab| {
        let host = ctx.host.clone();
        let close = IconButton::new(
            SharedString::from(format!("live-close:{key}")),
            "xmark",
            bay_widgets::tokens::hint("Close Tab (⌘W)", "Close Tab (Ctrl+W)"),
            r,
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let tab = tab.clone();
            host.edit(cx, |b| b.close_tab(&tab));
        });
        on_hover(in_row(close), GROUP, look)
            .absolute()
            .right_0()
            .top_0()
    });
    let end = trailing(look, item, completion);
    let end = if close.is_some() {
        off_hover(div(), GROUP, look).child(end)
    } else {
        div().child(end)
    };
    let spoken = if unread {
        format!("{}, unread", item.title)
    } else {
        item.title.clone()
    };
    let title = if unread {
        TextRole::Label
    } else {
        TextRole::Body
    };
    let position = item
        .pr
        .as_ref()
        .and_then(|p| p.stack.as_ref())
        .map(|s| s.position);
    row(format!("live-item:{key}"), spoken, look)
        .group(GROUP)
        .relative()
        .pl(px(LEAD + indent))
        .aria_selected(active)
        .map(|d| {
            if active {
                let edge = div()
                    .absolute()
                    .inset_0()
                    .rounded(px(row_corner()))
                    .border(px(SelectedRow::border(r)))
                    .shadow(raised(r))
                    .border_color(ctx.selected.edge);
                // The unread pip has the stripe's place.
                let stripe = ctx.selected.stripe().filter(|_| !unread);
                d.bg(ctx.selected.fill).child(edge).children(stripe)
            } else {
                pressed(d, r)
            }
        })
        .when(unread, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(indent))
                    .size(px(PIP))
                    .rounded_full()
                    .bg(ink(r.accent)),
            )
        })
        .child(
            div()
                .flex_none()
                .size(px(ICON))
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .child(
            label(title, ctx.text_step, item.title.clone()).text_color(if active {
                ctx.selected.text
            } else if completion.is_some() {
                ink(r.text_second)
            } else {
                ink(r.text)
            }),
        )
        .children(position.map(|position| {
            text(TextRole::Badge, r.text_second, position.to_string())
                .flex_none()
                .ml(px(space::TIGHT))
                .min_w(px(ICON))
                .h(px(ICON))
                .px(px(space::TIGHT))
                .rounded(px(corner::MARK))
                .bg(ink(r.selected))
                .flex()
                .items_center()
                .justify_center()
        }))
        .child(
            div()
                .relative()
                .flex_none()
                .min_w(px(SLOT))
                .h(px(SLOT))
                .flex()
                .items_center()
                .justify_end()
                .child(end)
                .children(close),
        )
        .when(completion.is_none(), |d| {
            d.on_hover(move |hovered, _, cx| {
                let key = hover_key.clone();
                hover(key, row_y, *hovered, cx);
            })
        })
        .on_click(move |event, _, cx| {
            let background = event.modifiers().secondary(cx);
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

/// The symbol a smaller row starts with.
fn lead(symbol: &'static str, roles: &Roles) -> Icon {
    Icon::new(symbol).size(11.).color(ink(roles.icon))
}

/// `label` of a smaller row, in the second color.
fn quiet(words: impl Into<SharedString>, roles: &Roles) -> Div {
    label(TextRole::Support, 0., words).text_color(ink(roles.text_second))
}

fn stack_row(look: Look, id: &str, repo: &str, count: usize, collapsed: bool) -> AnyElement {
    let r = look.roles;
    let name = repo.split('/').nth(1).unwrap_or(repo);
    let stack = id.to_owned();
    let spoken = if collapsed {
        "Expand pull request stack"
    } else {
        "Collapse pull request stack"
    };
    pressed(row(format!("live-stack:{id}"), spoken, look), r)
        .child(lead("square.stack.3d.up", r))
        .child(quiet(format!("{name} stack"), r))
        .child(pill(count, 16., r).mr(px(space::TIGHT)))
        .child(
            div().flex_none().w(px(SLOT)).flex().justify_center().child(
                Icon::new(if collapsed {
                    "chevron.right"
                } else {
                    "chevron.down"
                })
                .size(9.)
                .weight(600)
                .color(ink(r.icon)),
            ),
        )
        .on_click(move |_, _, cx| {
            super::change(cx, |s| {
                s.expanded_stacks.insert(stack.clone(), collapsed);
            });
        })
        .into_any_element()
}

fn more_row(look: Look, folder_id: &str, section: &str, count: usize) -> AnyElement {
    let r = look.roles;
    let key = format!("{folder_id}:{section}");
    let title = SharedString::from(format!("Show {count} More"));
    pressed(row(format!("live-more:{key}"), title.clone(), look), r)
        .child(lead("ellipsis", r))
        .child(quiet(title, r))
        .on_click(move |_, _, cx| {
            super::change(cx, |s| {
                s.show_all.insert(key.clone(), true);
            });
        })
        .into_any_element()
}

fn note(ctx: &BlockContext, look: Look, folder_id: &str) -> AnyElement {
    let r = look.roles;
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
    let (words, symbol) = if feed && read(|s| s.folders[folder_id].feed_paused()) {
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
    let words = SharedString::from(words);
    let host = ctx.host.clone();
    let opens = error.is_some() && !feed;
    row(format!("live-note:{folder_id}"), words.clone(), look)
        .map(|d| {
            if opens {
                pressed(d, r).on_click(move |_, _, cx| {
                    host.open_settings(Some("liveFolders"), None, cx);
                })
            } else {
                d.role(gpui::Role::Status)
            }
        })
        .gap(px(space::LABEL))
        .children(symbol.map(|symbol| {
            Icon::new(symbol)
                .size(10.)
                .color(ink(if loading { r.icon } else { r.problem }))
        }))
        .child(
            text(TextRole::Support, r.text_second, words)
                .flex_1()
                .min_w_0()
                .line_clamp(2),
        )
        .into_any_element()
}

fn completed_footer(look: Look, folder_id: &str, count: usize) -> AnyElement {
    let r = look.roles;
    let open = with(|m| m.completed_open.contains(folder_id)) == Some(true);
    let (folder, pressed_folder) = (folder_id.to_owned(), folder_id.to_owned());
    let title = SharedString::from(format!("{count} Completed"));
    row(format!("live-completed:{folder_id}"), title.clone(), look)
        .aria_expanded(open)
        .when(open, |d| d.bg(ink(r.hovered)))
        .child(lead("checkmark.circle", r))
        .child(quiet(title, r))
        .on_hover(move |hovered, _, cx| footer_hover(&folder, *hovered, cx))
        .on_click(move |_, _, cx| footer_hover(&pressed_folder, true, cx))
        .into_any_element()
}

fn completed_row(
    ctx: &BlockContext,
    look: Look,
    folder_id: &str,
    c: &bay_live::CompletedItem,
) -> AnyElement {
    let r = look.roles;
    let (symbol, tone, state) = completion_glyph(c.state);
    let (host, window, folder, item) = (
        ctx.host.clone(),
        ctx.window_id.clone(),
        folder_id.to_owned(),
        c.item.clone(),
    );
    let hover_folder = folder_id.to_owned();
    let title = SharedString::from(c.item.title.clone());
    let spoken = format!("{title}, {state}");
    pressed(
        row(format!("live-done:{folder_id}|{}", c.item.id), spoken, look),
        r,
    )
    .child(Icon::new(symbol).size(12.).color(look.colors.named(tone)))
    .child(quiet(title, r))
    .on_hover(move |hovered, _, cx| footer_hover(&hover_folder, *hovered, cx))
    .on_click(move |_, _, cx| super::open_item(&host, &window, &folder, &item, false, cx))
    .into_any_element()
}
