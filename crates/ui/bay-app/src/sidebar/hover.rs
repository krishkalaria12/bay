//! The card beside a hovered row (sidebar/HoverCard.tsx, hover.ts): a tab's title, site and state under its page's
//! last picture (tab_pictures.rs), a calendar favorite's agenda (calendar/preview.rs), a pinned Gmail or GitHub tab's
//! preview (site_preview.rs), or a closed folder's or group's tabs. It shows once the pointer has rested on a row, at
//! and stays while the pointer moves onto it. Clicks, drags and scrolling end it.

use std::{cell::Cell, collections::HashMap, rc::Rc, time::Duration};

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::AnimationExt as _;
use gpui::{
    AnyElement, App, Context, Global, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, deferred, div, prelude::FluentBuilder, px,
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
const CARD_PAD: f32 = 10.;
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
                if this.sidebar.hover_ticket == mine {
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

    /// A sidebar row's top in the window, by its key.
    pub fn row_top(&self, key: &str, cx: &Context<Self>) -> Option<f32> {
        let scroll = &self.sidebar.scroll;
        let y = self.list_row_y(key, cx)?;
        Some(f32::from(scroll.bounds().origin.y + scroll.offset().y) + y)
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
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card = self.sidebar.hover.clone()?;
        let inset = crate::window::layout::SIDEBAR_INSET;
        let mut width = CARD_WIDTH;
        let mut pad = CARD_PAD;
        // CalendarPreview and LiveItemCard's HoverSurface: its own shadow, and it comes out of the sidebar.
        let mut surface = false;
        let player = match &card.target {
            HoverTarget::Tab(id) => crate::media::hover_player(self, theme, id, cx),
            _ => None,
        };
        let media = player.is_some();
        let body = match &card.target {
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
                pad = 12.;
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
        let edge = if right {
            (sidebar_left + inset - 8. - width).max(8.)
        } else {
            sidebar_left + sidebar_width - inset + 8.
        };
        let left = card.anchor.map_or(edge, |(x, _, w, _)| {
            if right {
                let beside = (x - 8. - width).max(8.);
                if media { beside.min(edge) } else { beside }
            } else {
                let beside = x + w + 8.;
                if media { beside.max(edge) } else { beside }
            }
        });
        let (left, top) =
            if let (HoverTarget::Strip(_), Some((x, y, w, h))) = (&card.target, card.anchor) {
                (
                    (x + (w - width) / 2.).clamp(8., (viewport_width - width - 8.).max(8.)),
                    y + h + 5.,
                )
            } else {
                (left, (card.top - 6.).max(8.))
            };
        let tokens = bay_runtime::media::media_tokens(theme.dark);
        let panel = div()
            .id("hover-card")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .p(px(pad))
            .rounded(px(12.))
            .bg(color(if media {
                tokens.background
            } else {
                &theme.panel
            }))
            .border(px(0.5))
            .border_color(color(if media {
                tokens.border
            } else {
                &theme.panel_border
            }))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32 * 0.8),
                offset: gpui::point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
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
        let panel = if surface {
            let from = if right { 4. } else { -4. };
            let reduced = crate::new_tab::motion::reduced(cx);
            panel
                .with_animation(
                    SharedString::from(format!("hover-surface-{:?}", card.target)),
                    gpui::Animation::new(Duration::from_millis(if reduced { 1 } else { 140 }))
                        .with_easing(|t| 1. - (1. - t).powi(3)),
                    move |d, t| d.opacity(t).ml(px(from * (1. - t))),
                )
                .into_any_element()
        } else {
            panel.into_any_element()
        };
        Some(deferred(panel).with_priority(2).into_any_element())
    }

    fn tab_card(&self, theme: &Theme, tab_id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (tab, on_screen, asleep, profile) = {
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
            (tab, on_screen, shell.is_asleep(tab_id), profile)
        };
        let unread = self
            .shell
            .read(cx)
            .store
            .settings
            .value("unreadBadges")
            .is_none_or(|v| v.as_bool() != Some(false))
            .then(|| bay_runtime::unread::unread_from_title(&tab.url, &tab.title))
            .flatten();
        let away = !on_screen && bay_state::store::away_from_pin(&tab);
        let icon = self.shell.update(cx, |shell, _| {
            shell
                .engine
                .favicon(&profile, &tab.url, tab.favicon.as_deref())
        });
        let host = bay_core::input::url::host_of(&tab.url);
        let site = if host.is_empty() {
            bay_core::input::suggest::display_url(&tab.url)
        } else {
            host
        };
        let note = |text: String, symbol: Option<&'static str>| {
            div()
                .mt(px(if symbol.is_some() { 4. } else { 2. }))
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(11.5))
                .line_height(px(14.))
                .text_color(color(&theme.text_tertiary))
                .when_some(symbol, |d, symbol| {
                    d.child(
                        div()
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(symbol)
                                    .size(10.)
                                    .color(color(&theme.text_tertiary)),
                            ),
                    )
                })
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(text)),
                )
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
                .rounded_t(px(12.))
                .border_b(px(0.5))
                .border_color(color(&theme.panel_border))
                .child(gpui::img(p.image).w(px(CARD_WIDTH)).h(px(shown)))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .children(picture)
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(color(&theme.text_primary))
                        .line_clamp(2)
                        .child(SharedString::from(tab_title(&tab))),
                )
                .when(!tab.url.is_empty(), |d| {
                    d.child(
                        div()
                            .mt(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .relative()
                                    .size(px(14.))
                                    .flex_none()
                                    .when(asleep, |d| d.opacity(0.45))
                                    .child(crate::command_bar::tab_icon(
                                        tab.custom_icon.as_deref(),
                                        icon,
                                        &tab.url,
                                        14.,
                                        theme,
                                    ))
                                    .children(crate::page_engines::view::mark(
                                        self.shell.read(cx),
                                        theme,
                                        tab_id,
                                        14.,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .line_height(px(15.))
                                    .text_color(color(&theme.text_secondary))
                                    .child(SharedString::from(site)),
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
        let count = if ids.len() == 1 {
            "1 tab".to_owned()
        } else {
            format!("{} tabs", ids.len())
        };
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
                    div()
                        .id(("peek-row", i))
                        .h(px(28.))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .rounded(px(7.))
                        .hover(|d| d.bg(color(&theme.row_hover)))
                        .child(crate::command_bar::tab_icon(
                            custom.as_deref(),
                            icon,
                            &url,
                            14.,
                            theme,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(17.))
                                .text_size(px(12.5))
                                .text_color(color(&theme.text_tab))
                                .child(crate::site::fade_text(title)),
                        )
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
                div()
                    .mb(px(4.))
                    .ml(px(4.))
                    .text_size(px(12.))
                    .line_height(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(format!("{label} · {count}"))),
            )
            .children(rows)
            .when(more > 0, |d| {
                d.child(
                    div()
                        .mt(px(4.))
                        .ml(px(4.))
                        .text_size(px(11.5))
                        .line_height(px(14.))
                        .text_color(color(&theme.text_tertiary))
                        .child(SharedString::from(format!("and {more} more"))),
                )
            })
            .into_any_element()
    }
}
