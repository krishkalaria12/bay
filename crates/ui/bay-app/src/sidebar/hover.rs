//! The card beside a hovered row (sidebar/HoverCard.tsx, hover.ts): a tab's title, site and state under its page's
//! last picture (tab_pictures.rs), a calendar favorite's agenda (calendar/preview.rs), a pinned Gmail or GitHub tab's
//! preview (site_preview.rs), or a closed folder's or group's tabs. It shows once the pointer has rested on a row, and
//! stays while the pointer moves onto it. Clicks, drags and scrolling end it, and so does its row, the sidebar or the
//! window going elsewhere. Where it goes is bay_runtime::site::hover_card's.

use std::{cell::Cell, collections::HashMap, rc::Rc, time::Duration};

use bay_runtime::site::hover_card::{self, Tab as Beside};
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, TextRole, corner, motion, space};
use bay_widgets::Icon;
use bay_widgets::ui::{ListRow, ink, shadow, text, typed};
use gpui::AnimationExt as _;
use gpui::{
    AnyElement, App, AvailableSpace, Context, Global, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, deferred, div, point,
    prelude::FluentBuilder, px,
};

use super::tab_title;
use crate::window::BrowserWindow;

impl bay_calendar::CalendarWindow for BrowserWindow {
    fn window_id(&self) -> &str {
        &self.id
    }

    fn row_top(&self, key: &str, cx: &Context<Self>) -> Option<f32> {
        self.row_top(key, cx)
    }

    fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        self.dismiss_hover(cx);
    }
}

const SHOW_DELAY: Duration = Duration::from_millis(650);
const HIDE_DELAY: Duration = Duration::from_millis(160);
const CARD_WIDTH: f32 = 264.;
const CARD_PAD: f32 = space::ROW;
/// How far a card that comes out of the sidebar travels.
const SLIDE: f32 = 4.;
/// How big a tab's icon is on a card, and how faint a sleeping one's.
const ICON: f32 = 14.;
const ASLEEP: f32 = 0.45;
const PEEK_ROWS: usize = 8;
/// The page picture's tallest (HOVER_CARD_PREVIEW_HEIGHT).
const PREVIEW_HEIGHT: f32 = 140.;
type Anchor = (f32, f32, f32, f32);

#[derive(Default)]
struct TileAnchors(HashMap<(String, String), Anchor>);
impl Global for TileAnchors {}

fn anchor(bounds: gpui::Bounds<gpui::Pixels>) -> Anchor {
    (
        bounds.origin.x.into(),
        bounds.origin.y.into(),
        bounds.size.width.into(),
        bounds.size.height.into(),
    )
}

/// Records a tile's frame without adding pointer handlers to the renderer that owns it.
pub fn tile_anchor(window_id: &str, tab_id: &str) -> impl IntoElement {
    let key = (window_id.to_owned(), tab_id.to_owned());
    gpui::canvas(
        move |bounds, _, cx| {
            cx.default_global::<TileAnchors>()
                .0
                .insert(key, anchor(bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Keeps the row's actual bounds with its pointer handlers, including an individual Essentials tile.
pub fn watch(
    row: gpui::Stateful<gpui::Div>,
    view: gpui::WeakEntity<BrowserWindow>,
    target: HoverTarget,
    row_y: f32,
) -> gpui::Stateful<gpui::Div> {
    let frame = Rc::new(Cell::new(None));
    let probe = frame.clone();
    row.child(
        gpui::canvas(
            move |bounds, _, _| probe.set(Some(anchor(bounds))),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
    .on_hover(move |hovered, _, cx| {
        let _ = view.update(cx, |view, cx| {
            view.row_hover_at(target.clone(), row_y, *hovered, frame.get(), cx)
        });
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum HoverTarget {
    Strip(String),
    Tab(String),
    Folder(String),
    Group(String),
    /// A live folder's item, "<folder>|<item>" (LiveItemCard).
    Live(String),
}

/// The card shown: what for, and its row's top in the window.
#[derive(Clone, Debug)]
pub struct HoverCard {
    pub target: HoverTarget,
    pub top: f32,
    anchor: Option<Anchor>,
    /// Where its row was among the others when the pointer came onto it.
    spot: Option<f32>,
    /// The sidebar's left edge and width as the card is first drawn.
    sidebar: Cell<Option<(f32, f32)>>,
}

impl BrowserWindow {
    /// The tile renderer retains its local hover state and gives this scheduler the same transition.
    pub fn tile_hover(&mut self, tab_id: &str, hovered: bool, cx: &mut Context<Self>) {
        let anchor = self.tile_anchor(tab_id, cx);
        let y = self.list_row_y(&format!("t:{tab_id}"), cx).unwrap_or(0.);
        self.row_hover_at(HoverTarget::Tab(tab_id.to_owned()), y, hovered, anchor, cx);
    }

    /// Where the tab's tile was last drawn, if it's one.
    fn tile_anchor(&self, tab_id: &str, cx: &Context<Self>) -> Option<Anchor> {
        cx.try_global::<TileAnchors>()
            .and_then(|a| a.0.get(&(self.id.clone(), tab_id.to_owned())))
            .copied()
    }

    /// The pointer came onto a row (`row_y`: its top in the list) or left it.
    pub fn row_hover(
        &mut self,
        target: HoverTarget,
        row_y: f32,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        let anchor = match &target {
            HoverTarget::Tab(tab) => self.tile_anchor(tab, cx),
            _ => None,
        };
        self.row_hover_at(target, row_y, hovered, anchor, cx);
    }

    fn row_hover_at(
        &mut self,
        target: HoverTarget,
        row_y: f32,
        hovered: bool,
        anchor: Option<Anchor>,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            return self.hover_leave(cx);
        }
        if self.sidebar.renaming.is_some() || self.sidebar.target.is_some() {
            return;
        }
        if self
            .sidebar
            .hover
            .as_ref()
            .is_some_and(|h| h.target == target)
        {
            self.sidebar.hover_ticket += 1;
            return;
        }
        self.sidebar.hover_ticket += 1;
        let mine = self.sidebar.hover_ticket;
        let scroll = &self.sidebar.scroll;
        let card = HoverCard {
            spot: self.hover_spot(&target, cx),
            sidebar: Cell::new(None),
            target,
            top: anchor.map_or_else(
                || f32::from(scroll.bounds().origin.y + scroll.offset().y) + row_y,
                |a| a.1,
            ),
            anchor,
        };
        // Scrubbing across a row of tabs must not flash every intermediate page.
        if self.sidebar.hover.take().is_some() {
            cx.notify();
        }
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(SHOW_DELAY).await;
            let _ = view.update(cx, |this, cx| {
                if this.sidebar.hover_ticket == mine && !this.panel_is_open(cx) {
                    this.sidebar.hover = Some(card);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn hover_leave(&mut self, cx: &mut Context<Self>) {
        self.sidebar.hover_ticket += 1;
        let mine = self.sidebar.hover_ticket;
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(HIDE_DELAY).await;
            let _ = view.update(cx, |this, cx| {
                if this.sidebar.hover_ticket == mine && this.sidebar.hover.take().is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Where a card's tab is: its row's top in the window, or its place along the top.
    fn hover_spot(&self, target: &HoverTarget, cx: &Context<Self>) -> Option<f32> {
        let key = match target {
            HoverTarget::Strip(id) => {
                let tabs = self.shell.read(cx).store.view_tab_ids(&self.id, None);
                return tabs.iter().position(|tab| tab == id).map(|at| at as f32);
            }
            HoverTarget::Tab(id) => format!("t:{id}"),
            HoverTarget::Folder(id) => format!("f:{id}"),
            HoverTarget::Group(id) => format!("g:{id}"),
            HoverTarget::Live(key) => format!("l:{key}"),
        };
        self.row_top(&key, cx)
    }

    /// A sidebar row's top in the window, by its key.
    pub fn row_top(&self, key: &str, cx: &Context<Self>) -> Option<f32> {
        let scroll = &self.sidebar.scroll;
        let y = self.list_row_y(key, cx)?;
        Some(f32::from(scroll.bounds().origin.y + scroll.offset().y) + y)
    }

    /// The bottom left of a row or a favorite's tile in the window: where the keyboard opens its menu.
    pub(super) fn under_row(
        &self,
        key: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::Point<gpui::Pixels>> {
        if let Some(id) = key.strip_prefix("t:")
            && self
                .shell
                .read(cx)
                .store
                .tabs
                .get(id)
                .is_some_and(|t| t.pinned)
            && let Some((left, top, _, height)) = self.tile_anchor(id, cx)
        {
            return Some(point(px(left), px(top + height)));
        }
        let top = self.row_top(key, cx)?;
        let left = self.sidebar.scroll.bounds().left() + px(super::layout::SIDEBAR_INSET);
        let height = bay_runtime::sidebar::metrics(&self.shell.read(cx).store).row;
        Some(point(left, px(top + height as f32)))
    }

    /// A sidebar row's top in its list.
    fn list_row_y(&self, key: &str, cx: &Context<Self>) -> Option<f32> {
        let b = &self.shell.read(cx).store;
        let width = f64::from(super::inner_width(self.sidebar_width(cx)));
        let layout = super::layouts::layout(self.shell.read(cx), &self.id, None, width, false);
        // A live folder's item: its block's place, and its row's in the block.
        if let Some((folder, item)) = key.strip_prefix("l:").and_then(|k| k.split_once('|')) {
            let block = layout.row(&format!("l:{folder}")).map_or(0., |r| r.y);
            let at = crate::live::block_of(b, &self.id, None, folder)
                .rows
                .iter()
                .find(|p| matches!(&p.row, bay_live::rows::BlockRow::Item { item: it, .. } if it.id == item))
                .map_or(0., |p| p.y);
            return Some((block + at) as f32);
        }
        // A favorite's tile: its grid's row.
        layout.row(key).map(|row| row.y as f32).or_else(|| {
            layout
                .tab_top(key.strip_prefix("t:")?)
                .map(|top| top as f32)
        })
    }

    /// The dev harness's hover on a row, by its key.
    #[cfg(feature = "harness")]
    pub fn dev_hover(&mut self, key: &str, cx: &mut Context<Self>) {
        let target = match key.split_once(':') {
            Some(("t", id)) => HoverTarget::Tab(id.to_owned()),
            Some(("f", id)) => HoverTarget::Folder(id.to_owned()),
            Some(("g", id)) => HoverTarget::Group(id.to_owned()),
            Some(("l", key)) => HoverTarget::Live(key.to_owned()),
            _ => return,
        };
        let y = self.list_row_y(key, cx).unwrap_or(0.);
        self.row_hover(target, y, true, cx);
    }

    /// Clicks, menus, drags and scrolling: the card's row no longer holds it.
    pub fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        self.sidebar.hover_ticket += 1;
        if self.sidebar.hover.take().is_some() {
            cx.notify();
        }
    }

    /// Whether a panel, prompt or dialog is open in the window: a hover card never shows beside or over one.
    pub fn panel_is_open(&self, cx: &App) -> bool {
        if self.bookmark_dialog.is_some()
            || self.live_icon.is_some()
            || self.space_panel.is_some()
            || self.sidebar.overview.is_open()
            || super::new_menu::is_open(&self.id, cx)
            || crate::prompts::is_asking(&self.id, cx)
        {
            return true;
        }
        let shell = self.shell.read(cx);
        let shown = shell.shown_tabs(&self.id);
        let ui = shell.store.window_ui.get(&self.id);
        ui.is_some_and(|ui| ui.panel.open || ui.downloads_open)
            || crate::media::popover_open(&shell.media.state, &self.id, &shown)
            || shown.iter().any(|tab| {
                crate::prompts::is_prompting(tab, cx)
                    || crate::site::tab(tab, cx).popover.is_some()
                    || crate::ask::is_open(tab)
            })
    }

    /// The card, beside the sidebar (`sidebar_left`: its left edge in the window) on the page's side.
    pub fn render_hover_card(
        &self,
        theme: &Theme,
        sidebar_left: f32,
        sidebar_width: f32,
        right: bool,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sidebar = (sidebar_left, sidebar_width, right);
        let strip = self.strip_focus.is_focused(window);
        if window.last_input_was_keyboard() && (strip || self.sidebar_focus.is_focused(window)) {
            let key = self.sidebar.keyboard_row.as_deref()?;
            let tab = self.row_tab(key, cx)?;
            let card = HoverCard {
                target: if strip {
                    HoverTarget::Strip(tab)
                } else {
                    HoverTarget::Tab(tab)
                },
                top: self.row_top(key, cx).unwrap_or_default(),
                anchor: strip.then(|| (0., 0., f32::from(window.viewport_size().width), 42.)),
                spot: None,
                sidebar: Cell::new(None),
            };
            return self.hover_card(&card, theme, sidebar, window, true, cx);
        }
        let card = self.sidebar.hover.as_ref()?;
        let position = (sidebar_left, sidebar_width);
        let drawn = card.sidebar.replace(Some(position));
        let stays = drawn.is_none_or(|drawn| drawn == position)
            && self.hover_spot(&card.target, cx) == card.spot;
        let card = card.clone();
        let shown = stays
            .then(|| self.hover_card(&card, theme, sidebar, window, false, cx))
            .flatten();
        if shown.is_none() {
            // Its tab went, or it isn't where the card is any more.
            let view = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, cx| view.dismiss_hover(cx));
            });
        }
        shown
    }

    fn hover_card(
        &self,
        card: &HoverCard,
        theme: &Theme,
        (sidebar_left, sidebar_width, right): (f32, f32, bool),
        window: &gpui::Window,
        keyboard: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut width = CARD_WIDTH;
        let mut pad = CARD_PAD;
        // CalendarPreview and LiveItemCard's HoverSurface: its own shadow, and it comes out of the sidebar.
        let mut surface = false;
        let player = match &card.target {
            HoverTarget::Tab(id) if !keyboard => crate::media::hover_player(self, theme, id, cx),
            _ => None,
        };
        let body = match &card.target {
            HoverTarget::Tab(id) | HoverTarget::Strip(id) if keyboard => {
                let b = &self.shell.read(cx).store;
                let tab = b.tabs.get(id)?;
                let r = theme.roles(Ground::Panel);
                let mut details = div().flex().flex_col().gap(px(space::TIGHT));
                if let Some(panes) = b.split_of(id) {
                    let rank = panes.tab_ids.iter().position(|t| t == id)? + 1;
                    let active = if b.active_tab_id_ref(&self.id, None) == Some(id) {
                        " · Active"
                    } else {
                        ""
                    };
                    details = details.child(text(
                        TextRole::Support,
                        r.text_second,
                        format!("Pane {rank} of {}{active}", panes.tab_ids.len()),
                    ));
                }
                details = details.child(text(TextRole::Label, r.text, tab_title(tab)));
                if !tab.url.is_empty() {
                    details = details.child(text(
                        TextRole::Support,
                        r.text_second,
                        bay_runtime::sidebar::tab_site(b, tab),
                    ));
                }
                if b.split_of(id).is_some() {
                    details = details.child(text(
                        TextRole::Support,
                        r.text_second,
                        "← → Choose pane · Enter to open · Delete to close",
                    ));
                }
                details.into_any_element()
            }
            _ if let Some(player) = player => {
                (width, pad) = (crate::media::HOVER_SIZE.0, 0.);
                player
            }
            HoverTarget::Tab(id) if crate::calendar::preview::shows(id, cx) => {
                (width, pad) = (
                    crate::calendar::preview::WIDTH,
                    crate::calendar::preview::PAD,
                );
                surface = true;
                crate::calendar::preview::card(self, theme, id, cx)
            }
            HoverTarget::Tab(id) => match super::site_preview::site_of(self, id, cx) {
                Some(site) => {
                    let (body, w) = super::site_preview::card(self, theme, id, site, cx);
                    width = w;
                    body
                }
                None => self.tab_card(theme, id, cx)?,
            },
            HoverTarget::Strip(id) => self.tab_card(theme, id, cx)?,
            HoverTarget::Live(key) => {
                let (body, w) = crate::live::card::card(self, theme, key, cx)?;
                width = w;
                surface = true;
                body
            }
            HoverTarget::Folder(id) | HoverTarget::Group(id) => {
                let shell = self.shell.read(cx);
                let b = &shell.store;
                if b.settings.value("previewFolders").and_then(|v| v.as_bool()) == Some(false) {
                    return None;
                }
                let (label, ids) = match &card.target {
                    HoverTarget::Folder(_) => {
                        let name = b.pinned_folders.get(id)?.name.clone();
                        let name = if name.is_empty() {
                            "New Folder".to_owned()
                        } else {
                            name
                        };
                        (name, b.folder_tab_ids(id, true))
                    }
                    _ => {
                        let group = b.groups.get(id)?;
                        (b.group_label(group), group.tab_ids.clone())
                    }
                };
                if ids.is_empty() {
                    return None;
                }
                self.peek_card(theme, &label, &ids, cx)
            }
        };
        let beside = if let (HoverTarget::Strip(_), Some((left, top, width, height))) =
            (&card.target, card.anchor)
        {
            Beside::Top {
                left,
                top,
                width,
                height,
            }
        } else {
            let inset = crate::window::layout::SIDEBAR_INSET;
            Beside::Row {
                left: sidebar_left + inset,
                right: sidebar_left + sidebar_width - inset,
                top: card.top,
                height: card.anchor.map_or_else(
                    || bay_runtime::sidebar::metrics(&self.shell.read(cx).store).row as f32,
                    |(_, _, _, height)| height,
                ),
                sidebar_right: right,
            }
        };
        let r = theme.roles(Ground::Panel);
        let viewport = window.viewport_size();
        let panel = div()
            .id("hover-card")
            .when(
                !surface && matches!(card.target, HoverTarget::Tab(_) | HoverTarget::Strip(_)),
                |d| {
                    // A long title can wrap beyond the window, especially at enlarged scale.
                    // Leave room for the strip above it and keep the rest reachable on hover.
                    d.max_w((viewport.width - px(16.)).max(px(64.)))
                        .max_h((viewport.height - px(64.)).max(px(64.)))
                        .overflow_y_scroll()
                },
            )
            .relative()
            .w(px(width))
            .p(px(pad))
            .rounded(px(corner::CARD))
            .bg(ink(r.panel))
            .border(px(if r.contrast { 1. } else { 0.5 }))
            .border_color(ink(r.panel_edge))
            .shadow(shadow(Depth::Raised, r.dark))
            .occlude()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    // Onto the card: it stays.
                    this.sidebar.hover_ticket += 1;
                } else {
                    this.hover_leave(cx);
                }
            }))
            .child(body);
        let panel = if surface && !bay_widgets::motion::reduced(cx) {
            let from = if right { SLIDE } else { -SLIDE };
            panel
                .with_animation(
                    SharedString::from(format!("hover-surface-{:?}", card.target)),
                    gpui::Animation::new(Duration::from_secs_f64(motion::SWITCH))
                        .with_easing(|t| 1. - (1. - t).powi(3)),
                    move |d, t| d.opacity(t).left(px(from * (1. - t))),
                )
                .into_any_element()
        } else {
            panel.into_any_element()
        };
        // Laid out on its own first: where it goes depends on how tall it is.
        let placed = gpui::canvas(
            move |_, window, cx| {
                let mut panel = panel;
                let size = panel.layout_as_root(AvailableSpace::min_size(), window, cx);
                let room = window.viewport_size();
                let (left, top) = hover_card::place(
                    beside,
                    (size.width.into(), size.height.into()),
                    (room.width.into(), room.height.into()),
                );
                panel.prepaint_at(point(px(left), px(top)), window, cx);
                panel
            },
            |_, mut panel, window, cx| panel.paint(window, cx),
        )
        .absolute()
        .inset_0();
        Some(deferred(placed).with_priority(2).into_any_element())
    }

    fn tab_card(&self, theme: &Theme, tab_id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (tab, on_screen, asleep, profile, unread, site) = {
            let shell = self.shell.read(cx);
            let b = &shell.store;
            let tab = b.tabs.get(tab_id)?.clone();
            let active = b.active_tab_id(&self.id, None);
            let on_screen = active.as_deref() == Some(tab_id)
                || active
                    .as_deref()
                    .and_then(|a| b.split_of(a))
                    .is_some_and(|s| s.tab_ids.iter().any(|t| t == tab_id));
            let profile = b.engine_profile(&tab.space_id);
            let unread = super::rows::unread_of(b, &tab);
            let site = bay_runtime::sidebar::tab_site(b, &tab);
            let asleep = shell.is_asleep(tab_id);
            (tab, on_screen, asleep, profile, unread, site)
        };
        let away = !on_screen && bay_state::store::away_from_pin(&tab);
        let icon = self.shell.update(cx, |shell, _| {
            shell
                .engine
                .favicon(&profile, &tab.url, tab.favicon.as_deref())
        });
        let r = &theme.roles(Ground::Panel);
        let note = |words: String, symbol: Option<&'static str>| {
            typed(div(), TextRole::Support)
                .text_color(ink(r.text_faint))
                .mt(px(space::TIGHT))
                .flex()
                .items_center()
                .gap(px(space::LABEL))
                .children(symbol.map(|symbol| {
                    div()
                        .size(px(ICON))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(symbol).size(10.).color(ink(r.text_faint)))
                }))
                .child(div().min_w_0().truncate().child(SharedString::from(words)))
        };
        // What's on a background tab's page: its last picture, never a private window's (PagePreview).
        let picture = (!on_screen
            && !tab.url.is_empty()
            && !bay_state::store::is_incognito_space(&tab.space_id))
        .then(|| super::tab_pictures::last_picture(tab_id))
        .flatten()
        .map(|p| {
            // The page's top, at the card's width: the picture keeps its shape and the frame crops the rest.
            let shown = if p.width > 0. {
                CARD_WIDTH * p.height / p.width
            } else {
                PREVIEW_HEIGHT
            };
            div()
                .h(px(shown.min(PREVIEW_HEIGHT)))
                .m(px(-CARD_PAD))
                .mb(px(CARD_PAD))
                .overflow_hidden()
                .rounded_t(px(corner::CARD))
                .border_b(px(0.5))
                .border_color(ink(r.separator))
                .child(gpui::img(p.image).w(px(CARD_WIDTH)).h(px(shown)))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .children(picture)
                .child(text(TextRole::Label, r.text, tab_title(&tab)))
                .when(!tab.url.is_empty(), |d| {
                    d.child(
                        div()
                            .mt(px(space::TIGHT))
                            .flex()
                            .items_center()
                            .gap(px(space::LABEL))
                            .child(
                                div()
                                    .relative()
                                    .size(px(ICON))
                                    .flex_none()
                                    .when(asleep, |d| d.opacity(ASLEEP))
                                    .child(crate::command_bar::tab_icon(
                                        tab.custom_icon.as_deref(),
                                        icon,
                                        &tab.url,
                                        ICON,
                                        r,
                                    ))
                                    .children(crate::page_engines::view::mark(
                                        self.shell.read(cx),
                                        theme,
                                        tab_id,
                                        ICON,
                                    )),
                            )
                            .child(
                                text(TextRole::Support, r.text_second, site)
                                    .flex_1()
                                    .min_w_0(),
                            ),
                    )
                })
                .when_some(unread, |d, unread| {
                    use bay_runtime::unread::{Unread, unread_label};
                    d.child(note(
                        match unread {
                            Unread::Count(n) => format!("{} unread", unread_label(n)),
                            Unread::Dot => "Unread".to_owned(),
                        },
                        Some("circle.fill"),
                    ))
                })
                .when(!on_screen && asleep, |d| {
                    d.child(note("This tab needs to reload".into(), Some("moon.zzz")))
                })
                .when_some(
                    away.then(|| tab.pinned_url.clone()).flatten(),
                    |d, pinned| {
                        d.child(note(
                            format!("Pinned: {}", bay_core::input::suggest::display_url(&pinned)),
                            None,
                        ))
                    },
                )
                .into_any_element(),
        )
    }

    fn peek_card(
        &self,
        theme: &Theme,
        label: &str,
        ids: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = bay_runtime::library::lists::tab_count(ids.len());
        let r = &theme.roles(Ground::Panel);
        let rows: Vec<AnyElement> = ids
            .iter()
            .take(PEEK_ROWS)
            .enumerate()
            .filter_map(|(i, id)| {
                let (title, profile, url, favicon, custom) = {
                    let b = &self.shell.read(cx).store;
                    let t = b.tabs.get(id)?;
                    (
                        tab_title(t),
                        b.engine_profile(&t.space_id),
                        t.url.clone(),
                        t.favicon.clone(),
                        t.custom_icon.clone(),
                    )
                };
                let icon = self.shell.update(cx, |shell, _| {
                    shell.engine.favicon(&profile, &url, favicon.as_deref())
                });
                let (shell, w, tab) = (self.shell.clone(), self.id.clone(), id.clone());
                Some(
                    ListRow::new(("peek-row", i), title, r)
                        .lead(crate::command_bar::tab_icon(
                            custom.as_deref(),
                            icon,
                            &url,
                            ICON,
                            r,
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.dismiss_hover(cx);
                            super::rows::click_tab(
                                &shell,
                                &w,
                                &tab,
                                gpui::Modifiers::default(),
                                cx,
                            );
                        }))
                        .into_any_element(),
                )
            })
            .collect();
        let more = ids.len().saturating_sub(PEEK_ROWS);
        div()
            .flex()
            .flex_col()
            .child(
                text(
                    TextRole::Section,
                    r.text_second,
                    format!("{label} · {count}"),
                )
                .mb(px(space::TIGHT))
                .truncate(),
            )
            // The rows' fill stands out of the text by their own padding.
            .child(div().mx(px(-space::SMALL)).children(rows))
            .when(more > 0, |d| {
                d.child(
                    text(TextRole::Support, r.text_faint, format!("and {more} more"))
                        .mt(px(space::TIGHT)),
                )
            })
            .into_any_element()
    }
}

pub fn forget_closed(b: &bay_state::Browser, cx: &mut App) {
    if cx.has_global::<TileAnchors>() {
        cx.global_mut::<TileAnchors>().0.retain(|(w, t), _| {
            b.windows.contains_key(w) && b.tabs.get(t).is_some_and(|tab| tab.pinned)
        });
    }
}
