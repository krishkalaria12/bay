//! The card beside a hovered row (sidebar/HoverCard.tsx, hover.ts): a tab's title, site and state under its page's
//! last picture (tab_pictures.rs), a calendar favorite's agenda (calendar/preview.rs), a pinned Gmail or GitHub tab's
//! preview (site_preview.rs), or a closed folder's or group's tabs. It shows once the pointer has rested on a row, at
//! once while one already shows, and stays while the pointer moves onto it. Clicks, drags and scrolling end it.

use std::time::Duration;

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, deferred, div, prelude::FluentBuilder, px,
};

use super::tab_title;
use crate::window::BrowserWindow;

const SHOW_DELAY: Duration = Duration::from_millis(650);
const HIDE_DELAY: Duration = Duration::from_millis(160);
const CARD_WIDTH: f32 = 264.;
const CARD_PAD: f32 = 10.;
const PEEK_ROWS: usize = 8;
/// The page picture's tallest (HOVER_CARD_PREVIEW_HEIGHT).
const PREVIEW_HEIGHT: f32 = 140.;

#[derive(Clone, Debug, PartialEq)]
pub enum HoverTarget {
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
}

impl BrowserWindow {
    /// The pointer came onto a row (`row_y`: its top in the list) or left it.
    pub fn row_hover(
        &mut self,
        target: HoverTarget,
        row_y: f32,
        hovered: bool,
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
            top: f32::from(scroll.bounds().origin.y + scroll.offset().y) + row_y,
        };
        if self.sidebar.hover.is_some() {
            self.sidebar.hover = Some(card);
            return cx.notify();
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
        let width = b
            .settings
            .value("sidebarWidth")
            .and_then(|v| v.as_f64())
            .unwrap_or(f64::from(crate::window::layout::SIDEBAR_WIDTH));
        let layout = super::sidebar_layout(
            b,
            &self.id,
            None,
            f64::from(super::inner_width(width as f32)),
            super::field_shown(b, &self.id),
        );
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

    /// The card, beside the sidebar (`sidebar_left`: its left edge in the window) on the page's side.
    pub fn render_hover_card(
        &self,
        theme: &Theme,
        sidebar_left: f32,
        sidebar_width: f32,
        right: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card = self.sidebar.hover.clone()?;
        let inset = crate::window::layout::SIDEBAR_INSET;
        let mut width = CARD_WIDTH;
        let mut pad = CARD_PAD;
        let player = match &card.target {
            HoverTarget::Tab(id) => crate::media::hover_player(self, theme, id, cx),
            _ => None,
        };
        let body = match &card.target {
            _ if let Some(player) = player => {
                (width, pad) = (crate::media::HOVER_SIZE.0, 0.);
                player
            }
            HoverTarget::Tab(id) if crate::calendar::preview::shows(self, id, cx) => {
                (width, pad) = (
                    crate::calendar::preview::WIDTH,
                    crate::calendar::preview::PAD,
                );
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
            HoverTarget::Live(key) => {
                let (body, w) = crate::live::card::card(self, theme, key, cx)?;
                width = w;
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
        let left = if right {
            (sidebar_left + inset - 8. - width).max(8.)
        } else {
            sidebar_left + sidebar_width - inset + 8.
        };
        let panel = div()
            .id("hover-card")
            .absolute()
            .left(px(left))
            .top(px((card.top - 6.).max(8.)))
            .w(px(width))
            .p(px(pad))
            .rounded(px(12.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(color(&theme.panel_border))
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
        let away = !on_screen && bay_state::store::away_from_pin(&tab);
        let icon = self.shell.update(cx, |shell, _| {
            shell
                .engine
                .favicon(&profile, &tab.url, tab.favicon.as_deref())
        });
        let host = bay_core::input::url::host_of(&tab.url);
        let site = if host.is_empty() {
            tab.url.clone()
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
