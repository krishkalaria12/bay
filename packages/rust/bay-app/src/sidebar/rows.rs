//! Each sidebar row's look and handlers (TabRow.tsx, PinnedGrid.tsx, GroupBlock.tsx, FolderBlock.tsx, SpaceTitle.tsx,
//! Sidebar.tsx PinnedDivider and NewTabRow).

use bay_runtime::sidebar::{DragSource, Row, RowKind, Section};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Div, Entity, Modifiers, MouseButton, Role, SharedString, Stateful,
    WeakEntity, Window, div, img, prelude::*, px, rgb,
};

use super::{SidebarDrag, menus, space_glyph, tab_title};
use crate::app::{Shell, update_store};
use crate::tokens::{group_color, sidebar_tokens};
use crate::window::BrowserWindow;

const SLEEPING_OPACITY: f32 = 0.45;

/// What every row needs, read once per frame.
pub struct RowContext {
    view: WeakEntity<BrowserWindow>,
    shell: Entity<Shell>,
    pub(super) window_id: String,
    /// Another space than the window's (a neighbour the pager shows).
    space_id: Option<String>,
    theme: Theme,
    width: f32,
    metrics: bay_runtime::sidebar::Metrics,
    active: Option<String>,
    selection: Vec<String>,
    keyboard_row: Option<String>,
    /// The drop's line: before this row, or after it.
    line_before: Option<String>,
    line_after: Option<String>,
    into: Option<String>,
    renaming: Option<String>,
    rename_field: Entity<bay_widgets::text_input::TextInput>,
    folds: std::collections::HashMap<String, f64>,
    highlights: std::collections::HashMap<String, bay_runtime::sidebar_rows::Highlight>,
    hovered_tile: Option<String>,
    pressed_tile: Option<String>,
    badges: bay_runtime::sidebar_tiles::Badges,
    drag: bay_runtime::sidebar_drag::Motion,
}

impl RowContext {
    pub fn new(
        view: &BrowserWindow,
        theme: &Theme,
        width: f32,
        cx: &mut Context<BrowserWindow>,
    ) -> Self {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let target = view.sidebar.target.clone();
        let layout = super::layouts::layout(
            shell,
            &view.id,
            None,
            super::inner_width(width) as f64,
            false,
        );
        let (line_before, line_after) = match target.as_ref().and_then(|t| t.gap_before.clone()) {
            Some(tail) if tail.starts_with("tail:") => (None, tail_row(&layout.rows, &tail)),
            other => (other, None),
        };
        let now = crate::motion::now();
        let folds = if view.sidebar.rows.has_folds() {
            b.groups
                .keys()
                .map(|id| format!("g:{id}"))
                .chain(b.pinned_folders.keys().map(|id| format!("f:{id}")))
                .chain(std::iter::once("fold:pinned".to_owned()))
                .filter_map(|key| view.sidebar.rows.progress(&key, now).map(|p| (key, p)))
                .collect()
        } else {
            std::collections::HashMap::new()
        };
        let active = b.active_tab_id(&view.id, None);
        let reduced = cx.reduce_motion();
        let highlights = if view.sidebar.rows.has_switch(now, reduced) {
            layout
                .rows
                .iter()
                .filter(|r| matches!(r.kind, RowKind::Tab(_) | RowKind::Split { .. }))
                .filter_map(|r| {
                    let selected = active.as_ref().is_some_and(|id| r.tab_ids.contains(id));
                    view.sidebar
                        .rows
                        .highlight(&r.tab_ids, selected, now, reduced)
                        .map(|highlight| (r.key.clone(), highlight))
                })
                .collect()
        } else {
            std::collections::HashMap::new()
        };
        Self {
            view: cx.entity().downgrade(),
            shell: view.shell.clone(),
            window_id: view.id.clone(),
            space_id: None,
            theme: theme.clone(),
            width,
            metrics: bay_runtime::sidebar::metrics(b),
            active,
            selection: b.selection.get(&view.id).cloned().unwrap_or_default(),
            keyboard_row: view.sidebar.keyboard_row.clone(),
            line_before,
            line_after,
            into: target.and_then(|t| t.into),
            renaming: view.sidebar.renaming.clone(),
            rename_field: view.rename_field.clone(),
            folds,
            highlights,
            hovered_tile: view.sidebar.hovered_tile.clone(),
            pressed_tile: view.sidebar.pressed_tile.clone(),
            drag: view.sidebar.drag.motion.clone(),
            badges: view.sidebar.badges.clone(),
        }
    }

    /// The rows of `space_id` instead of the window's space.
    pub fn in_space(mut self, space_id: &str, cx: &gpui::App) -> Self {
        self.active = self
            .shell
            .read(cx)
            .store
            .active_tab_id(&self.window_id, Some(space_id));
        self.space_id = Some(space_id.to_owned());
        self
    }

    pub fn row(&self, r: &Row, window: &mut Window, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let body = match &r.kind {
            RowKind::Tiles {
                ids,
                columns,
                tile_width,
            } => self.tiles(ids, *columns, *tile_width, window, cx),
            RowKind::SpaceTitle => self.space_title(cx),
            RowKind::Tab(id) => self.tab(r, id, cx),
            RowKind::Split { id, tabs } => self.split(r, id, tabs, cx),
            RowKind::Group { id, collapsed } => self.group(r, id, *collapsed, cx),
            RowKind::Folder { id, collapsed } => self.folder(r, id, *collapsed, cx),
            RowKind::EmptyFolder => div()
                .h(px(self.metrics.row as f32))
                .pl(px(9.))
                .flex()
                .items_center()
                .text_size(px(13.))
                .text_color(color(&self.theme.text_tertiary))
                .child("Drag tabs here")
                .into_any_element(),
            RowKind::Divider => crate::tidy::divider::divider(
                &self.shell,
                &self.window_id,
                self.space_id.as_deref(),
                &self.theme,
                cx,
            ),
            RowKind::NewTab => self.new_tab(),
            RowKind::Live(id) => self.live_folder(r, id, cx),
            RowKind::File(file) => {
                let place = crate::desktop::files::Place {
                    shell: self.shell.clone(),
                    view: self.view.clone(),
                    window: window.window_handle(),
                    window_id: self.window_id.clone(),
                };
                let keyboard = self.keyboard_row.as_deref() == Some(r.key.as_str());
                crate::desktop::files::render(place, file, &self.theme, keyboard)
            }
        };
        let accent = color(&self.theme.accent);
        let hover = match &r.kind {
            RowKind::Tab(id) => Some(super::hover::HoverTarget::Tab(id.clone())),
            RowKind::Folder {
                id,
                collapsed: true,
            } => Some(super::hover::HoverTarget::Folder(id.clone())),
            RowKind::Group {
                id,
                collapsed: true,
            } => Some(super::hover::HoverTarget::Group(id.clone())),
            _ => None,
        };
        let row_y = r.y as f32;
        div()
            .id(SharedString::from(format!("wrap:{}", r.key)))
            .when_some(hover, |d, target| {
                super::hover::watch(d, self.view.clone(), target, row_y)
            })
            .relative()
            .w_full()
            .h(px(r.height as f32))
            .pl(px(r.indent as f32))
            .child(body)
            .when(self.line_before.as_deref() == Some(r.key.as_str()), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(r.indent as f32))
                        .right_0()
                        .top(px(-2.))
                        .h(px(2.))
                        .rounded(px(1.))
                        .bg(accent),
                )
            })
            .when(self.line_after.as_deref() == Some(r.key.as_str()), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(r.indent as f32))
                        .right_0()
                        .bottom(px(-2.))
                        .h(px(2.))
                        .rounded(px(1.))
                        .bg(accent),
                )
            })
            .into_any_element()
    }

    /// ClosingTabRow keeps the deleted tab's label, icon and selection while its room closes.
    pub fn closing(
        &self,
        tab: &bay_state::model::Tab,
        active: bool,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let icon = if let Some(icon) = &tab.custom_icon {
            custom_icon(icon, self.metrics.icon as f32, None, &self.theme)
        } else {
            let profile = self.shell.read(cx).store.engine_profile(&tab.space_id);
            let image = self
                .shell
                .update(cx, |shell, _| {
                    shell
                        .engine
                        .favicon(&profile, &tab.url, tab.favicon.as_deref())
                })
                .or_else(|| crate::engine::bundled::site_icon(&tab.url, self.theme.dark));
            match image {
                Some(image) => img(image)
                    .size(px(self.metrics.icon as f32))
                    .rounded(px(3.))
                    .into_any_element(),
                None if tab.url.is_empty() => {
                    super::tab_icon::new_tab_mark(self.metrics.icon as f32, self.theme.dark)
                }
                None => super::tab_icon::fallback(&tab.url, self.metrics.icon as f32, &self.theme),
            }
        };
        self.row_frame(&format!("closing:{}", tab.id), active)
            .pointer_events_none()
            .child(icon)
            .child(label(&tab_title(tab)))
            .into_any_element()
    }

    /// A live folder's block (crate::live::block), its stray tabs drawn as tab rows.
    fn live_folder(&self, r: &Row, folder_id: &str, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let layout =
            crate::live::block_of(&self.shell.read(cx).store, &self.window_id, None, folder_id);
        let strays = layout
            .rows
            .iter()
            .filter_map(|p| match &p.row {
                bay_live::rows::BlockRow::Stray(tab) => Some(tab.clone()),
                _ => None,
            })
            .map(|tab| {
                let row = Row {
                    key: format!("t:{tab}"),
                    kind: RowKind::Tab(tab.clone()),
                    section: None,
                    parent: None,
                    indent: 0.,
                    y: r.y,
                    height: self.metrics.row,
                    tab_ids: vec![tab.clone()],
                };
                let el = self.tab(&row, &tab, cx);
                (tab, el)
            })
            .collect();
        let context = crate::live::block::BlockContext {
            view: self.view.clone(),
            shell: self.shell.clone(),
            window_id: self.window_id.clone(),
            theme: self.theme.clone(),
            row_y: r.y as f32,
            keyboard_row: self.keyboard_row.clone(),
            rename_field: (self.renaming.as_deref() == Some(r.key.as_str()))
                .then(|| self.rename_field.clone()),
            strays,
        };
        crate::live::block::render(context, r.height as f32, folder_id, cx)
    }

    pub(crate) fn favicon(
        &self,
        tab_id: &str,
        size: f32,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        self.favicon_inner(tab_id, size, true, cx)
    }

    fn favicon_inner(
        &self,
        tab_id: &str,
        size: f32,
        custom: bool,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        tab_favicon(&self.shell, &self.theme, tab_id, size, custom, cx)
    }

    /// The handlers every tab row and tile shares: a click (⌘ and ⇧ select), a middle click closes, a right click opens
    /// its menu, a double click renames it, and it drags.
    fn tab_handlers(
        &self,
        el: Stateful<Div>,
        tab_id: &str,
        title: &str,
        tile: bool,
    ) -> Stateful<Div> {
        let (s1, s2, s3) = (self.shell.clone(), self.shell.clone(), self.shell.clone());
        let (w1, w2) = (self.window_id.clone(), self.window_id.clone());
        let view = self.view.clone();
        let (t1, t2, t3, t4) = (
            tab_id.to_owned(),
            tab_id.to_owned(),
            tab_id.to_owned(),
            tab_id.to_owned(),
        );
        let selection = self.selection.clone();
        let picture_shell = self.shell.clone();
        let picture_view = self.view.clone();
        let picture_window = self.window_id.clone();
        let drag_view = self.view.clone();
        let ghost = (
            SharedString::from(title.to_owned()),
            color(&self.theme.panel),
            color(&self.theme.text_primary),
        );
        let drag = SidebarDrag {
            source: DragSource::Tabs {
                ids: if selection.contains(&t4) && selection.len() > 1 {
                    selection
                } else {
                    vec![t4]
                },
                tile,
                split: false,
            },
            window_id: self.window_id.clone(),
        };
        el.on_click(move |event, window, cx| {
            if event.click_count() == 2 {
                let key = format!("t:{t1}");
                start_rename(&view, &key, window, cx);
                return;
            }
            click_tab(&s1, &w1, &t1, event.modifiers(), cx);
        })
        .on_mouse_down(MouseButton::Middle, move |_, _, cx| {
            let t = t2.clone();
            update_store(&s2, cx, |b| b.close_tab(&t));
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            menus::tab_menu(&s3, &w2, &t3, cx);
        })
        .drag_threshold(4.)
        .on_drag(drag, move |drag, grab, window, cx| {
            if tile {
                let _ = drag_view.update(cx, |view, cx| {
                    view.sidebar.pressed_tile = None;
                    cx.notify();
                });
            }
            crate::motion::prepare_drag(picture_shell.read(cx), &picture_window, window);
            super::drag_motion::begin(&picture_view, drag, grab, ghost.clone(), window, cx)
        })
    }

    fn tiles(
        &self,
        ids: &[String],
        columns: usize,
        tile_width: f64,
        window: &mut Window,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let theme = &self.theme;
        let _ = columns;
        let accent = color(&theme.accent);
        let cells: Vec<AnyElement> = ids
            .iter()
            .map(|id| {
                let selected = self.active.as_deref() == Some(id.as_str());
                let multi = self.selection.contains(id);
                let keyboard = self.keyboard_row.as_deref() == Some(format!("t:{id}").as_str());
                let (title, away, unread, meeting, sound) = {
                    let b = &self.shell.read(cx).store;
                    let t = b.tabs.get(id);
                    let badges = b
                        .settings
                        .value("unreadBadges")
                        .is_none_or(|v| v.as_bool() != Some(false));
                    let playing = b.live.get(id).is_some_and(|l| l.playing_audio);
                    (
                        t.map(tab_title).unwrap_or_default(),
                        t.is_some_and(bay_state::store::away_from_pin),
                        t.filter(|_| badges)
                            .and_then(|t| bay_runtime::unread::unread_from_title(&t.url, &t.title)),
                        t.and_then(|t| crate::calendar::badge_text(t, b.now())),
                        t.and_then(|t| {
                            if t.muted {
                                Some("speaker.slash.fill")
                            } else {
                                playing.then_some("speaker.wave.2.fill")
                            }
                        }),
                    )
                };
                let glass =
                    cfg!(target_os = "macos") && theme.glass && window.liquid_glass_available();
                let hovered = self.hovered_tile.as_deref() == Some(id.as_str());
                let pressed = self.pressed_tile.as_deref() == Some(id.as_str());
                let badge = self.badges.value(id, crate::motion::now()) as f32;
                let selected_tile = selected.then(|| {
                    let tab = self.shell.read(cx).store.tabs.get(id).cloned()?;
                    let emoji = tab.custom_icon.as_deref().filter(|icon| !icon.starts_with("symbol:"));
                    let image = if tab.custom_icon.is_none() {
                        let profile = self.shell.read(cx).store.engine_profile(&tab.space_id);
                        self.shell.update(cx, |shell, _| shell.engine.favicon(&profile, &tab.url, tab.favicon.as_deref()))
                            .or_else(|| crate::engine::bundled::site_icon(&tab.url, theme.dark))
                    } else { None };
                    super::tiles::selected(emoji, image, tile_width as f32, self.metrics.tile as f32, theme, glass)
                }).flatten();
                let icon = self.favicon(id, self.metrics.icon as f32, cx);
                let icon =
                    crate::media::badged(icon, self.shell.read(cx), id, 16., true, theme.dark);
                let line = self.line_before.as_deref() == Some(format!("t:{id}").as_str());
                let tokens = sidebar_tokens(theme.dark);
                let (back_shell, back_tab) = (self.shell.clone(), id.clone());
                // PinnedGrid.tsx PinnedTile: the shown tile is a raised card (a dark rim round a light fill with a
                // brighter top edge); the others rest on a faint fill and hairline.
                let tile = div()
                    .id(SharedString::from(format!("tile:{id}")))
                    .group("tile")
                    .relative()
                    .w(px(tile_width as f32))
                    .h(px(self.metrics.tile as f32))
                    .rounded(px(10.))
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .when(self.keyboard_row.as_deref() == Some(format!("t:{id}").as_str()), |tile| tile.aria_active_descendant())
                    .aria_label(SharedString::from(title.clone()))
                    .map(|t| {
                        if glass {
                            let fill = if selected { &theme.pinned_selected_fill } else if pressed { &theme.tab_pressed } else if hovered || multi { &theme.tab_hover } else { &theme.pinned_resting };
                            return t.flex().items_center().justify_center()
                                .child(gpui::liquid_glass().absolute().inset_0().corner_radius(px(10.)).tint(color(&bay_widgets::glass_tint(theme, fill, selected && !pressed, theme.dark))).pointer_events_none())
                                .when_some(selected_tile, |t, (image, _)| t.child(div().absolute().inset_0().child(img(image).size_full()).pointer_events_none()))
                                .when(multi && !selected, |t| t.child(div().absolute().inset_0().rounded(px(10.)).border(px(1.)).border_color(tokens.drag_border).pointer_events_none()))
                                .child(icon);
                        }
                        if let Some((image, template)) = selected_tile {
                            return t.flex().items_center().justify_center()
                                .child(div().absolute().inset_0().rounded(px(10.)).overflow_hidden().child(img(image).size_full()).pointer_events_none())
                                .when(!template, |t| t.child(icon));
                        }
                        if !selected {
                            return t
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(color(if multi {
                                    &theme.tab_hover
                                } else {
                                    &theme.pinned_resting
                                }))
                                .border(px(if multi { 1. } else { 0.5 }))
                                .border_color(if multi {
                                    tokens.drag_border
                                } else {
                                    color(&theme.pinned_resting_stroke)
                                })
                                .hover(|t| t.bg(color(&theme.tab_hover)))
                                .active(|t| t.bg(color(&theme.tab_pressed)))
                                .child(icon);
                        }
                        t.p(px(1.))
                            .bg(color(&theme.pinned_selected_rim))
                            .shadow(vec![gpui::BoxShadow {
                                color: if theme.dark {
                                    gpui::hsla(0., 0., 1., 0.15)
                                } else {
                                    gpui::hsla(0., 0., 0., 0.12)
                                },
                                offset: gpui::point(px(0.), px(0.5)),
                                blur_radius: px(1.5),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                            .child(
                                div()
                                    .size_full()
                                    .rounded(px(9.))
                                    .bg(color(&theme.pinned_selected_fill))
                                    .border_t(px(1.))
                                    .border_color(color(&theme.pinned_selected_outline))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon),
                            )
                    })
                    .when(keyboard, |t| {
                        t.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(10.))
                                .border(px(2.))
                                .border_color(accent),
                        )
                    })
                    .when(away || badge.abs() > 0.001, |t| {
                        // Away from its pinned page: the way back, in the top right (PinnedGrid's back-to-pin badge).
                        t.child(
                            div()
                                .id(SharedString::from(format!("back-to-pin:{id}")))
                                .absolute()
                                .top(px(3.))
                                .right(px(3.))
                                .size(px(14.))
                                .opacity(badge.clamp(0., 1.))
                                .scale((0.4 + 0.6 * badge).max(0.01))
                                .when(!away, |d| d.pointer_events_none())
                                .rounded_full()
                                .bg(tokens.badge)
                                .flex()
                                .items_center()
                                .justify_center()
                                .role(Role::Button)
        .focusable().tab_stop(true).keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                                .aria_label("Back to Pinned URL")
                                .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                                    "Back to Pinned URL (⌘↩)",
                                    "Back to Pinned URL (Ctrl+Enter)",
                                )))
                                .child(
                                    Icon::new("arrow.uturn.backward")
                                        .size(7.)
                                        .weight(700)
                                        .color(tokens.badge_glyph),
                                )
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let t = back_tab.clone();
                                    update_store(&back_shell, cx, |b| b.return_to_pinned_url(&t));
                                }),
                        )
                    })
                    .when_some(unread, |t, unread| {
                        t.child(unread_badge(unread, away, theme.dark))
                    })
                    .when_some(meeting, |t, text| {
                        t.child(crate::calendar::preview::badge(text, theme))
                    })
                    .when_some(sound, |t, symbol| {
                        t.child(
                            div().absolute().bottom(px(3.)).right(px(4.)).child(
                                div().w(px(12.)).h(px(10.)).flex().items_center().justify_center().child(
                                    Icon::new(symbol).size(8.).color(color(&theme.text_secondary)),
                                ),
                            ),
                        )
                    })
                    .when(line, |t| {
                        t.child(
                            div()
                                .absolute()
                                .left(px(-4.))
                                .top(px(4.))
                                .bottom(px(4.))
                                .w(px(2.))
                                .bg(accent),
                        )
                    });
                let tile_view = self.view.clone();
                let hover_id = id.clone();
                let press_view = self.view.clone();
                let press_id = id.clone();
                let tile = tile.child(super::hover::tile_anchor(&self.window_id, id)).on_hover(move |hovered, _, cx| {
                    let _ = tile_view.update(cx, |view, cx| {
                        if *hovered { view.sidebar.hovered_tile = Some(hover_id.clone()); }
                        else if view.sidebar.hovered_tile.as_ref() == Some(&hover_id) { view.sidebar.hovered_tile = None; }
                        view.tile_hover(&hover_id, *hovered, cx);
                        cx.notify();
                    });
                }).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = press_view.update(cx, |view, cx| { view.sidebar.pressed_tile = Some(press_id.clone()); cx.notify(); });
                });
                super::dev::record(|| serde_json::json!({"kind":"tile", "window":self.window_id,"tab":id,"at":crate::motion::now(),"away":away,"badge":badge,"selected":selected,"hovered":hovered,"pressed":pressed,"glass":glass}));
                let cell=self.drag.cell(&format!("t:{id}"),tile_width,crate::motion::now());
                div().relative().flex_none().w(px(cell.width as f32)).h(px(self.metrics.tile as f32)).ml(px(cell.lead as f32)).mr(px(if cell.source {-6.}else{0.})).overflow_hidden().opacity(if cell.source {0.}else{1.})
                    .child(self.tab_handlers(tile,id,&title,true))
                    .child(super::drag_motion::anchor(&self.window_id,&format!("t:{id}"),0.,0.,0.)).into_any_element()
            })
            .collect();
        let tail = self.line_after.as_deref() == Some("tiles");
        div()
            .flex()
            .flex_wrap()
            .gap(px(bay_runtime::sidebar::TILE_GAP as f32))
            .children(cells)
            .when(tail, |d| {
                d.child(div().w(px(2.)).h(px(self.metrics.tile as f32)).bg(accent))
            })
            .into_any_element()
    }

    fn space_title(&self, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let theme = &self.theme;
        let (space, name, icon, folded) = {
            let b = &self.shell.read(cx).store;
            let w = b.windows.get(&self.window_id);
            let space = w.and_then(|w| b.spaces.get(&w.space_id)).cloned();
            match space {
                Some(s) => (
                    s.id.clone(),
                    s.name.clone(),
                    s.icon.clone(),
                    s.folded.unwrap_or(false),
                ),
                None => return div().into_any_element(),
            }
        };
        let (fold, menu) = (self.shell.clone(), self.shell.clone());
        let (s1, s2, w) = (space.clone(), space.clone(), self.window_id.clone());
        let w_menu = w.clone();
        div()
            .id("space-title")
            .group("space-title")
            .h(px(self.metrics.row as f32))
            .pl(px(8.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(10.))
            .hover(|d| d.bg(color(&theme.tab_hover)))
            .role(Role::Button)
            .focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
            .aria_label(SharedString::from(format!(
                "{} {name}",
                if folded { "Expand" } else { "Fold" }
            )))
            .child(
                div()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(space_glyph(
                        icon.as_deref(),
                        &name,
                        self.metrics.icon as f32 - 2.,
                        theme,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(name.clone())),
            )
            .child(
                div()
                    .size(px(12.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new("chevron.down")
                            .rotated(
                                ((self.folds.get("fold:pinned").copied().unwrap_or(if folded {
                                    0.
                                } else {
                                    1.
                                }) - 1.)
                                    * std::f64::consts::FRAC_PI_2)
                                    as f32,
                            )
                            .size(9.)
                            .color(color(&theme.text_secondary)),
                    ),
            )
            .child(
                // Its fill shows while the title row is hovered (SpaceTitle.tsx), not only the button.
                div()
                    .id("space-menu")
                    .w(px(26.))
                    .h(px(22.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .group_hover("space-title", |d| {
                        let mut fill = sidebar_tokens(theme.dark).group_title;
                        fill.a *= 0.12;
                        d.bg(fill)
                    })
                    .active(|d| d.bg(color(&theme.tab_pressed)))
                    .role(Role::Button)
                    .focusable()
                    .tab_stop(true)
                    .keyboard_click_on_key_down()
                    .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                    .aria_label(SharedString::from(format!("{name} menu")))
                    .tooltip(bay_widgets::tooltip("Space menu"))
                    .child(
                        Icon::new("ellipsis")
                            .size(12.)
                            .weight(600)
                            .color(color(&theme.text_secondary)),
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        menus::space_menu(&menu, &w_menu, &s2, cx);
                    }),
            )
            .on_click(move |_, _, cx| {
                let (space, w) = (s1.clone(), w.clone());
                update_store(&fold, cx, |b| {
                    b.record_sidebar_edit(Some(&w), |b| {
                        b.update_space(
                            &space,
                            bay_state::store::SpacePatch {
                                folded: Some(!folded),
                                ..Default::default()
                            },
                        )
                    })
                });
            })
            .on_mouse_down(MouseButton::Right, {
                let (shell, w, space) = (self.shell.clone(), self.window_id.clone(), space);
                move |_, _, cx| {
                    cx.stop_propagation();
                    menus::space_menu(&shell, &w, &space, cx);
                }
            })
            .into_any_element()
    }

    /// A row's surface (TabRow.tsx TabRowBody's Surface): 9 in at its start, 6 at its end, its fill by state.
    fn row_frame(&self, key: &str, selected: bool) -> Stateful<Div> {
        self.row_frame_with(key, selected, 0.5)
    }

    /// `row_frame` with the active fill's border this wide (a split row's is 1).
    fn row_frame_with(&self, key: &str, selected: bool, border: f32) -> Stateful<Div> {
        let theme = &self.theme;
        let keyboard = self.keyboard_row.as_deref() == Some(key);
        let into = self.into.as_deref().is_some_and(|i| key.ends_with(i));
        let frame = div()
            .id(SharedString::from(key.to_owned()))
            .group("row")
            .relative()
            .h(px(self.metrics.row as f32))
            .w_full()
            .pl(px(9.))
            .pr(px(6.))
            .flex()
            .items_center()
            .rounded(px(10.))
            .text_size(px(13.))
            .text_color(color(&theme.text_tab))
            .when(selected, |row| {
                row.text_color(color(&theme.tab_selected_text))
            })
            .when(selected || self.highlights.contains_key(key), |row| {
                let motion = self.highlights.get(key);
                let offset = motion.map_or(0., |h| h.offset) as f32;
                row.child(
                    selected_fill(
                        div()
                            .id("active-fill")
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(offset))
                            .bottom(px(-offset))
                            .rounded(px(10.))
                            .pointer_events_none(),
                        theme,
                        border,
                    )
                    .opacity(motion.map_or(1., |h| h.opacity) as f32),
                )
            })
            .when(!selected && key != "new-tab", |row| {
                row.hover(|row| row.bg(color(&theme.tab_hover)))
                    .active(|row| row.bg(color(&theme.tab_pressed)))
            })
            .when(into, |row| row.bg(color(&theme.tab_pressed)));
        keyboard_ring(
            frame.when(keyboard, |row| row.aria_active_descendant()),
            keyboard,
            theme,
        )
    }

    fn tab(&self, r: &Row, tab_id: &str, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let theme = &self.theme;
        // What the row shows of its tab, read without copying the tab.
        let (title, is_row, is_unloaded, muted, loading, playing) = {
            let b = &self.shell.read(cx).store;
            let Some(t) = b.tabs.get(tab_id) else {
                return div().into_any_element();
            };
            let live = b.live.get(tab_id);
            (
                tab_title(t),
                t.is_row(),
                t.is_unloaded(),
                t.muted,
                live.is_some_and(|l| l.is_loading),
                live.is_some_and(|l| l.playing_audio),
            )
        };
        let selected = self.active.as_deref() == Some(tab_id);
        let multi = !selected && self.selection.iter().any(|s| s == tab_id);
        let renaming = self.renaming.as_deref() == Some(r.key.as_str());
        let icon = self.favicon(tab_id, self.metrics.icon as f32, cx);
        let icon = crate::media::badged(icon, self.shell.read(cx), tab_id, 16., true, theme.dark);
        let (close_symbol, close_label) = match (is_row, is_unloaded) {
            (false, _) => (
                "xmark",
                crate::tokens::hint("Close Tab (⌘W)", "Close Tab (Ctrl+W)"),
            ),
            (true, true) => ("xmark", "Remove Pinned Tab"),
            (true, false) => (
                "minus",
                crate::tokens::hint("Unload Tab (⌘W)", "Unload Tab (Ctrl+W)"),
            ),
        };
        let (close, mute) = (self.shell.clone(), self.shell.clone());
        let (t_close, t_mute) = (tab_id.to_owned(), tab_id.to_owned());
        let unloaded = is_row && is_unloaded;
        let tokens = sidebar_tokens(theme.dark);
        let close_button = icon_button(format!("close:{tab_id}"), close_symbol, close_label, theme)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let t = t_close.clone();
                update_store(&close, cx, |b| {
                    if unloaded {
                        b.remove_tab(&t)
                    } else {
                        b.close_tab(&t)
                    }
                });
            });
        let spinner = (loading && !renaming).then(|| {
            div().mr(px(2.)).child(
                Icon::new("circle.dotted")
                    .size(12.)
                    .color(color(&theme.text_secondary)),
            )
        });
        let frame = self
            .row_frame(&r.key, selected)
            .role(Role::Tab)
            .aria_selected(selected)
            .aria_label(SharedString::from(title.clone()))
            .when(multi, |row| {
                row.bg(tokens.multi_selected)
                    .border(px(0.5))
                    .border_color(tokens.multi_selected_stroke)
                    .pl(px(8.5))
                    .pr(px(5.5))
            })
            .child(icon)
            .when(playing || muted, |row| {
                row.child(
                    div()
                        .id(SharedString::from(format!("mute:{tab_id}")))
                        .role(Role::Button)
                        .aria_label(if muted { "Unmute Site" } else { "Mute Site" })
                        .focusable()
                        .tab_stop(true)
                        .keyboard_click_on_key_down()
                        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                        .ml(px(6.))
                        .w(px(18.))
                        .h(px(16.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(bay_widgets::tooltip(if muted {
                            "Unmute Site"
                        } else {
                            "Mute Site"
                        }))
                        .child(
                            Icon::new(if muted {
                                "speaker.slash"
                            } else {
                                "speaker.wave.2"
                            })
                            .size(12.)
                            .color(color(&theme.text_tab)),
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let t = t_mute.clone();
                            update_store(&mute, cx, |b| {
                                let muted = b.tabs.get(&t).is_some_and(|t| t.muted);
                                b.set_site_muted(&t, !muted);
                            });
                        }),
                )
            })
            .child(if renaming {
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(5.))
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                label(&title).into_any_element()
            })
            .when(!renaming, |row| {
                row.child(hover_slot(spinner, close_button))
            });
        self.tab_handlers(frame, tab_id, &title, false)
            .into_any_element()
    }

    fn split(
        &self,
        r: &Row,
        split_id: &str,
        tabs: &[String],
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let theme = &self.theme;
        let selected = self.active.as_ref().is_some_and(|a| tabs.contains(a));
        let names: Vec<(String, String, AnyElement)> = tabs
            .iter()
            .map(|t| {
                let name = self
                    .shell
                    .read(cx)
                    .store
                    .tabs
                    .get(t)
                    .map(tab_title)
                    .unwrap_or_default();
                (
                    t.clone(),
                    name,
                    self.favicon(t, self.metrics.icon as f32, cx),
                )
            })
            .collect();
        let title = names
            .iter()
            .map(|(_, n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let first = tabs.first().cloned().unwrap_or_default();
        let (shell, w) = (self.shell.clone(), self.window_id.clone());
        let picture_shell = self.shell.clone();
        let picture_view = self.view.clone();
        let picture_window = self.window_id.clone();
        let ghost = (
            SharedString::from(title.clone()),
            color(&theme.panel),
            color(&theme.text_primary),
        );
        let drag = SidebarDrag {
            source: DragSource::Tabs {
                ids: tabs.to_vec(),
                tile: false,
                split: true,
            },
            window_id: self.window_id.clone(),
        };
        let menu_shell = self.shell.clone();
        let menu_w = self.window_id.clone();
        let menu_tab = first.clone();
        // TabRow.tsx SplitRowItem: 3 in at each end, each tab a pane of its own (SplitPane) beside a hairline.
        let mut row = self
            .row_frame_with(&r.key, selected, 1.)
            .px(px(3.))
            .role(Role::Tab)
            .aria_label(SharedString::from(format!("Split view, {title}")));
        for (i, (tab, name, icon)) in names.into_iter().enumerate() {
            let pane_active = self.active.as_deref() == Some(tab.as_str());
            let (pane_shell, pane_window, pane_tab) =
                (self.shell.clone(), self.window_id.clone(), tab.clone());
            let pane = div()
                .id(SharedString::from(format!("split-pane:{tab}")))
                .role(Role::Tab)
                .aria_label(name.clone())
                .aria_selected(pane_active)
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                .flex_1()
                .min_w_0()
                .h(px(self.metrics.row as f32 - 6.))
                .rounded(px(7.))
                .pl(px(6.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(color(if pane_active {
                    &theme.tab_selected_text
                } else {
                    &theme.text_tab
                }))
                .when(!pane_active, |d| d.hover(|d| d.bg(color(&theme.row_hover))))
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(16.))
                        .ml(px(7.))
                        .child(crate::site::fade_text_over(name, 24.)),
                )
                .on_click(move |event, _, cx| {
                    cx.stop_propagation();
                    click_tab(&pane_shell, &pane_window, &pane_tab, event.modifiers(), cx);
                });
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .when(i > 0, |d| {
                        d.child(
                            div()
                                .w(px(1.))
                                .h(px(16.))
                                .mr(px(2.))
                                .flex_none()
                                .bg(color(&theme.divider)),
                        )
                    })
                    .child(pane),
            );
        }
        let _ = split_id;
        row.on_click(move |_, _, cx| {
            let (t, w) = (first.clone(), w.clone());
            update_store(&shell, cx, |b| b.activate(&t, Some(&w)));
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            menus::tab_menu(&menu_shell, &menu_w, &menu_tab, cx);
        })
        .drag_threshold(4.)
        .on_drag(drag, move |drag, grab, window, cx| {
            crate::motion::prepare_drag(picture_shell.read(cx), &picture_window, window);
            super::drag_motion::begin(&picture_view, drag, grab, ghost.clone(), window, cx)
        })
        .into_any_element()
    }

    fn group(
        &self,
        r: &Row,
        group_id: &str,
        collapsed: bool,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let theme = &self.theme;
        let tokens_title = sidebar_tokens(theme.dark).group_title;
        let (name, hex, first, icon) = {
            let b = &self.shell.read(cx).store;
            let Some(g) = b.groups.get(group_id) else {
                return div().into_any_element();
            };
            (
                b.group_label(g),
                g.color.as_deref().and_then(group_color),
                g.tab_ids.first().cloned(),
                g.icon.clone(),
            )
        };
        let name_color = hex.map_or(tokens_title, rgb);
        let leading: AnyElement = match (icon, first) {
            (Some(icon), _) => custom_icon(&icon, self.metrics.icon as f32, None, theme),
            (None, Some(first)) => self.favicon(&first, self.metrics.icon as f32, cx),
            _ => div().w(px(self.metrics.icon as f32)).into_any_element(),
        };
        let renaming = self.renaming.as_deref() == Some(r.key.as_str());
        let (toggle, close, menu) = (self.shell.clone(), self.shell.clone(), self.shell.clone());
        let (g1, g2, g3) = (
            group_id.to_owned(),
            group_id.to_owned(),
            group_id.to_owned(),
        );
        let (w1, w2) = (self.window_id.clone(), self.window_id.clone());
        let rename_view = self.view.clone();
        let key = r.key.clone();
        let picture_shell = self.shell.clone();
        let picture_view = self.view.clone();
        let picture_window = self.window_id.clone();
        let ghost = (
            SharedString::from(name.clone()),
            color(&theme.panel),
            color(&theme.text_primary),
        );
        let drag = SidebarDrag {
            source: DragSource::Group(group_id.to_owned()),
            window_id: self.window_id.clone(),
        };
        self.row_frame(&r.key, false)
            .role(Role::Button)
            .focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
            .aria_label(SharedString::from(format!(
                "{name}, {}",
                if collapsed { "collapsed" } else { "expanded" }
            )))
            .child(leading)
            .child(if renaming {
                div()
                    .flex_1()
                    .ml(px(5.))
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                // Dia: the name, then a chevron right after it (∨ open, › closed), no count.
                // GroupBlock.tsx tints the chevron withAlpha(name colour, 0.5), an rgba() string the native Symbol
                // can't parse (NSColor(hex:)), so the reference draws it in the template's own ink, as a folder's.
                named_chevron(
                    &name,
                    name_color,
                    tokens_title,
                    self.folds
                        .get(&r.key)
                        .copied()
                        .unwrap_or(if collapsed { 0. } else { 1. }),
                    true,
                )
                .into_any_element()
            })
            .when(!renaming, |row| {
                row.child(hover_slot(
                    None,
                    icon_button(
                        format!("close-group:{group_id}"),
                        "xmark",
                        "Close Group",
                        theme,
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let (g, w) = (g2.clone(), w2.clone());
                        update_store(&close, cx, |b| {
                            b.record_sidebar_edit(Some(&w), |b| b.close_group(&g))
                        });
                    }),
                ))
            })
            .on_click(move |event, window, cx| {
                if event.click_count() == 2 {
                    start_rename(&rename_view, &key, window, cx);
                    return;
                }
                let (g, w) = (g1.clone(), w1.clone());
                update_store(&toggle, cx, |b| {
                    b.record_sidebar_edit(Some(&w), |b| {
                        b.update_group(
                            &g,
                            bay_state::store::GroupPatch {
                                collapsed: Some(!collapsed),
                                ..Default::default()
                            },
                        )
                    })
                });
            })
            .on_mouse_down(MouseButton::Right, {
                let w = self.window_id.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    menus::group_menu(&menu, &w, &g3, cx);
                }
            })
            .drag_threshold(4.)
            .on_drag(drag, move |drag, grab, window, cx| {
                crate::motion::prepare_drag(picture_shell.read(cx), &picture_window, window);
                super::drag_motion::begin(&picture_view, drag, grab, ghost.clone(), window, cx)
            })
            .into_any_element()
    }

    fn folder(
        &self,
        r: &Row,
        folder_id: &str,
        collapsed: bool,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let theme = &self.theme;
        let (name, icon) = {
            let b = &self.shell.read(cx).store;
            match b.pinned_folders.get(folder_id) {
                Some(f) => (f.name.clone(), f.icon.clone()),
                None => return div().into_any_element(),
            }
        };
        let renaming = self.renaming.as_deref() == Some(r.key.as_str());
        // FolderBlock.tsx: its own icon, else a folder in the rows' ink, filled while closed.
        let leading = match icon {
            Some(icon) => custom_icon(&icon, self.metrics.icon as f32, None, theme),
            None => custom_icon(
                if collapsed {
                    "symbol:folder.fill"
                } else {
                    "symbol:folder"
                },
                self.metrics.icon as f32,
                Some(color(&theme.text_tab)),
                theme,
            ),
        };
        let empty = self
            .shell
            .read(cx)
            .store
            .folder_entries(folder_id)
            .is_empty();
        let name = if name.is_empty() {
            "New Folder".to_owned()
        } else {
            name
        };
        let (toggle, menu) = (self.shell.clone(), self.shell.clone());
        let (f1, f2) = (folder_id.to_owned(), folder_id.to_owned());
        let w1 = self.window_id.clone();
        let rename_view = self.view.clone();
        let key = r.key.clone();
        let picture_shell = self.shell.clone();
        let picture_view = self.view.clone();
        let picture_window = self.window_id.clone();
        let ghost = (
            SharedString::from(name.clone()),
            color(&theme.panel),
            color(&theme.text_primary),
        );
        let drag = SidebarDrag {
            source: DragSource::Folder(folder_id.to_owned()),
            window_id: self.window_id.clone(),
        };
        self.row_frame(&r.key, false)
            .role(Role::Button)
            .focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
            .aria_label(SharedString::from(format!(
                "{name}, {}",
                if collapsed { "collapsed" } else { "expanded" }
            )))
            .child(leading)
            .child(if renaming {
                div()
                    .flex_1()
                    .ml(px(5.))
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                // FolderBlock.tsx: the name in the rows' ink, the chevron in the group title's.
                named_chevron(
                    &name,
                    color(&theme.text_tab),
                    sidebar_tokens(theme.dark).group_title,
                    self.folds
                        .get(&r.key)
                        .copied()
                        .unwrap_or(if collapsed { 0. } else { 1. }),
                    !empty,
                )
                .into_any_element()
            })
            .on_click(move |event, window, cx| {
                if event.click_count() == 2 {
                    start_rename(&rename_view, &key, window, cx);
                    return;
                }
                let (f, w) = (f1.clone(), w1.clone());
                update_store(&toggle, cx, |b| {
                    b.record_sidebar_edit(Some(&w), |b| {
                        b.update_pinned_folder(&f, None, None, Some(!collapsed))
                    })
                });
            })
            .on_mouse_down(MouseButton::Right, {
                let w = self.window_id.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    menus::folder_menu(&menu, &w, &f2, cx);
                }
            })
            .drag_threshold(4.)
            .on_drag(drag, move |drag, grab, window, cx| {
                crate::motion::prepare_drag(picture_shell.read(cx), &picture_window, window);
                super::drag_motion::begin(&picture_view, drag, grab, ghost.clone(), window, cx)
            })
            .into_any_element()
    }

    /// Sidebar.tsx NewTabRow: + and "New Tab" in the list's fainter inks (brighter on hover), and ⌄ at its end for
    /// the open and recently closed tabs. ⌥ opens the new tab in a split.
    fn new_tab(&self) -> AnyElement {
        let theme = &self.theme;
        let tokens = sidebar_tokens(theme.dark);
        let (shell, w) = (self.shell.clone(), self.window_id.clone());
        let (menu_shell, menu_w) = (self.shell.clone(), self.window_id.clone());
        let _ = self.width;
        let keyboard = self.keyboard_row.as_deref() == Some("new-tab");
        let row = div()
            .id("new-tab")
            .when(keyboard, |row| row.aria_active_descendant())
            .group("new-tab")
            .relative()
            .h(px(self.metrics.row as f32))
            .w_full()
            .pl(px(9.))
            .pr(px(34.))
            .flex()
            .items_center()
            .rounded(px(10.))
            .text_size(px(13.))
            .text_color(tokens.new_tab_label)
            .hover(|row| {
                row.bg(tokens.new_tab_hover)
                    .text_color(tokens.new_tab_label_hover)
            })
            .active(|row| row.bg(tokens.new_tab_pressed))
            .role(Role::Button)
            .focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
            .aria_label("New Tab")
            .child(
                div()
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div().group_hover("new-tab", |d| d.invisible()).child(
                            Icon::new("plus")
                                .size(13.)
                                .weight(500)
                                .color(tokens.new_tab_icon),
                        ),
                    )
                    .child(
                        div()
                            .absolute()
                            .invisible()
                            .group_hover("new-tab", |d| d.visible())
                            .child(
                                Icon::new("plus")
                                    .size(13.)
                                    .weight(500)
                                    .color(tokens.new_tab_icon_hover),
                            ),
                    ),
            )
            .child(label("New Tab"))
            .child(
                div()
                    .id("new-tab-menu")
                    .absolute()
                    .right(px(6.))
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .hover(|b| b.bg(color(&theme.toolbar_hover)))
                    .active(|b| b.bg(color(&theme.toolbar_pressed)))
                    .role(Role::Button)
                    .focusable()
                    .tab_stop(true)
                    .keyboard_click_on_key_down()
                    .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                    .aria_label("Open and recently closed tabs")
                    .tooltip(bay_widgets::tooltip("Open and recently closed tabs"))
                    .child(
                        div().group_hover("new-tab", |d| d.invisible()).child(
                            Icon::new("chevron.down")
                                .size(10.)
                                .weight(600)
                                .color(color(&theme.text_tertiary)),
                        ),
                    )
                    .child(
                        div()
                            .absolute()
                            .invisible()
                            .group_hover("new-tab", |d| d.visible())
                            .child(
                                Icon::new("chevron.down")
                                    .size(10.)
                                    .weight(600)
                                    .color(color(&theme.text_secondary)),
                            ),
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        super::overflow::open(&menu_shell, &menu_w, cx);
                    }),
            )
            .on_click(move |event, _, cx| {
                let w = w.clone();
                if event.modifiers().alt {
                    update_store(&shell, cx, |b| {
                        let _ = b.open_split_pane(&w, bay_state::store::OpenPane::default());
                    });
                } else {
                    update_store(&shell, cx, |b| b.open_new_tab_panel(&w, None));
                }
            });
        keyboard_ring(row, keyboard, theme).into_any_element()
    }
}

/// The row a drop at a section's end draws its line under.
pub(super) fn tail_row(rows: &[Row], tail: &str) -> Option<String> {
    let last =
        |test: &dyn Fn(&Row) -> bool| rows.iter().rev().find(|r| test(r)).map(|r| r.key.clone());
    match tail {
        "tail:tiles" => Some("tiles".to_owned()),
        "tail:pinned" => last(&|r| r.section == Some(Section::Pinned)),
        "tail:pinnedGroups" => last(&|r| r.section == Some(Section::PinnedGroups)),
        "tail:list" => {
            last(&|r| r.section == Some(Section::List) && !matches!(r.kind, RowKind::NewTab))
        }
        other => {
            let parent = other
                .strip_prefix("tail:group:")
                .or_else(|| other.strip_prefix("tail:folder:"))?;
            last(&|r| r.parent.as_deref() == Some(parent)).or_else(|| {
                rows.iter()
                    .find(|r| r.key.ends_with(parent))
                    .map(|r| r.key.clone())
            })
        }
    }
}

/// A row's title (FadeLabel): 5 after the icon, 18 tall, fading at its end rather than cut with "…".
fn label(text: &str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .h(px(18.))
        // FadeLabel's text field draws its text 2 pt in: 5 pt of margin puts it 7 after the icon.
        .ml(px(7.))
        .child(crate::site::fade_text_over(text.to_owned(), 24.))
}

/// The active row's fill under its content (ActiveHighlight.tsx SelectedFill): the theme's fill, its border lighter
/// at the top than at the bottom (two colours), and its glow.
pub(crate) fn selected_fill(row: Stateful<Div>, theme: &Theme, border: f32) -> Stateful<Div> {
    let glow = color(&theme.tab_selected_shadow);
    row.bg(color(&theme.tab_selected))
        .border(px(border))
        .border_color(color(&theme.tab_selected_border[1]))
        .when(
            glow.a > 0. && theme.tab_selected_shadow_radius > 0.,
            |row| {
                row.shadow(vec![gpui::BoxShadow {
                    color: glow.into(),
                    offset: gpui::point(px(0.), px(0.5)),
                    blur_radius: px(theme.tab_selected_shadow_radius as f32),
                    spread_radius: px(0.),
                    inset: false,
                }])
            },
        )
        .child(
            div()
                .absolute()
                .top(px(-border))
                .left(px(-border))
                .right(px(-border))
                .bottom(px(-border))
                .rounded(px(10.))
                .border_t(px(border))
                .border_color(color(&theme.tab_selected_border[0])),
        )
}

/// The ring round the row the keyboard is on (keyboardFocus.tsx): 2 pt of the accent, over the row's own look.
fn keyboard_ring(row: Stateful<Div>, on: bool, theme: &Theme) -> Stateful<Div> {
    row.when(on, |row| {
        row.child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(10.))
                .border(px(2.))
                .border_color(color(&theme.accent)),
        )
    })
}

/// A row's small button (primitives.tsx IconButton at 22 pt, radius 6, a 10 pt semibold glyph).
fn icon_button(
    id: String,
    symbol: &'static str,
    label: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .tooltip(bay_widgets::tooltip(label))
        .child(
            Icon::new(symbol)
                .size(10.)
                .weight(600)
                .color(color(&theme.icon)),
        )
}

/// A row's own icon (TabIcon.tsx Icon): a symbol 3 pt under the box in its colour (or `ink`), or an emoji.
pub(crate) fn custom_icon(
    icon: &str,
    size: f32,
    ink: Option<gpui::Rgba>,
    theme: &Theme,
) -> AnyElement {
    let boxed = div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    if let Some(symbol) = icon.strip_prefix("symbol:") {
        let own = ink
            .is_none()
            .then(|| crate::symbol_colors::icon_color(Some(icon), theme.dark))
            .flatten();
        let tint = own.map_or_else(|| ink.unwrap_or_else(|| color(&theme.icon)), rgb);
        return boxed
            .child(Icon::new(symbol).size(size - 3.).weight(500).color(tint))
            .into_any_element();
    }
    boxed
        .text_size(px(size - 3.))
        .line_height(px(size))
        .child(SharedString::from(icon.to_owned()))
        .into_any_element()
}

/// A group's or folder's name (GroupBlock.tsx, FolderBlock.tsx): medium, as wide as its text with 8 more for its fade,
/// then a 9 pt chevron at half its colour that turns with the fold (∨ open, › closed). An empty folder has none.
fn named_chevron(
    name: &str,
    ink: gpui::Rgba,
    chevron_ink: gpui::Rgba,
    open: f64,
    chevron: bool,
) -> Div {
    let mut faded = chevron_ink;
    // withAlpha (sidebar/tokens.ts) replaces the ink's alpha.
    faded.a = 0.5;
    div()
        .flex_1()
        .min_w_0()
        .h(px(18.))
        .ml(px(5.))
        .flex()
        .items_center()
        .child(
            // As wide as its (hidden) text; the fading label draws over it and the 8 after.
            div()
                .relative()
                .flex_shrink(1.)
                .min_w_0()
                .pr(px(8.))
                .overflow_hidden()
                .whitespace_nowrap()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(ink)
                .child(div().invisible().child(SharedString::from(name.to_owned())))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(2.))
                        .right_0()
                        .child(crate::site::fade_text_over(name.to_owned(), 24.)),
                ),
        )
        .when(chevron, |d| {
            d.child(
                div()
                    .size(px(10.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new("chevron.down")
                            .rotated(((open - 1.) * std::f64::consts::FRAC_PI_2) as f32)
                            .size(9.)
                            .weight(600)
                            .color(faded),
                    ),
            )
        })
}

/// HoverSlot.tsx: at least 22 wide at the row's end, showing `rest` until the row is hovered and `hover` over it then,
/// so hovering never moves the title.
fn hover_slot(rest: Option<Div>, hover: Stateful<Div>) -> Div {
    div()
        .relative()
        .min_w(px(22.))
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_end()
        .children(rest.map(|rest| rest.group_hover("row", |d| d.invisible())))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .flex()
                .items_center()
                .invisible()
                .group_hover("row", |d| d.visible())
                .child(hover),
        )
}

/// A click on a tab's row (sidebar/actions.ts clickTab): ⌘ adds it to the selection, ⇧ selects from the last clicked
/// to it, else it's shown and the selection goes.
pub fn click_tab(
    shell: &Entity<Shell>,
    window_id: &str,
    tab_id: &str,
    modifiers: Modifiers,
    cx: &mut App,
) {
    let (w, t) = (window_id.to_owned(), tab_id.to_owned());
    shell.update(cx, |shell, cx| {
        let anchors = &mut shell.anchors;
        let b = &mut shell.store;
        let current = b.selection.get(&w).cloned().unwrap_or_default();
        let active = b.active_tab_id(&w, None);
        if modifiers.platform {
            let mut base = if current.is_empty() {
                active.into_iter().collect()
            } else {
                current
            };
            if let Some(i) = base.iter().position(|id| *id == t) {
                base.remove(i);
            } else {
                base.push(t.clone());
            }
            anchors.insert(w.clone(), t);
            let next = if base.len() > 1 { base } else { Vec::new() };
            b.set_selection(&w, &next);
            return shell.changed(cx);
        }
        if modifiers.shift {
            let view = b.view_tab_ids(&w, None);
            let anchor = anchors
                .get(&w)
                .cloned()
                .or(active)
                .unwrap_or_else(|| t.clone());
            if let (Some(from), Some(to)) = (
                view.iter().position(|id| *id == anchor),
                view.iter().position(|id| *id == t),
            ) {
                let (lo, hi) = if from < to { (from, to) } else { (to, from) };
                b.set_selection(&w, &view[lo..=hi]);
                return shell.changed(cx);
            }
        }
        anchors.insert(w.clone(), t.clone());
        b.set_selection(&w, &[]);
        b.activate(&t, Some(&w));
        shell.changed(cx);
    });
}

/// Starts renaming the row in place: its field takes the keyboard with its name selected.
pub fn start_rename(
    view: &WeakEntity<BrowserWindow>,
    key: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let key = key.to_owned();
    let _ = view.update(cx, |view, cx| view.begin_rename(&key, window, cx));
}

/// A favorite's unread count, or a dot, in the tile's top corner (UnreadBadge): the left one while the tile is away
/// from its pinned page, whose way back holds the right.
fn unread_badge(unread: bay_runtime::unread::Unread, away: bool, dark: bool) -> AnyElement {
    use bay_runtime::unread::{Unread, unread_label};
    let ring = color(if dark {
        "rgba(0,0,0,0.45)"
    } else {
        "rgba(255,255,255,0.9)"
    });
    let (body, label) = match unread {
        Unread::Count(count) => {
            let text = unread_label(count);
            (
                div()
                    .h(px(15.))
                    .min_w(px(15.))
                    .px(px(4.))
                    .rounded(px(7.5))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(9.))
                    .line_height(px(11.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(gpui::white())
                    .child(SharedString::from(text.clone())),
                format!("{text} unread"),
            )
        }
        Unread::Dot => (div().size(px(9.)).rounded(px(4.5)), "Unread".to_owned()),
    };
    div()
        .absolute()
        .top(px(2.))
        .when(away, |d| d.left(px(2.)))
        .when(!away, |d| d.right(px(2.)))
        .child(
            body.id("unread")
                .bg(color(UNREAD_BADGE_RED))
                .border(px(1.5))
                .border_color(ring)
                .aria_label(SharedString::from(label)),
        )
        .into_any_element()
}

/// The system's notification red (sidebar/constants.ts UNREAD_BADGE_RED).
const UNREAD_BADGE_RED: &str = "#FF3B30";

/// A tab's icon as its row shows it: its custom icon (when `custom`), its page's icon, a bundled site icon, or the
/// fallback mark; dimmed while its page is out of memory, with its page engine's mark.
pub(crate) fn tab_favicon(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    size: f32,
    custom: bool,
    cx: &mut App,
) -> AnyElement {
    let (profile, url, icon, custom) = {
        let b = &shell.read(cx).store;
        match b.tabs.get(tab_id) {
            Some(t) => (
                b.engine_profile(&t.space_id),
                t.url.clone(),
                t.favicon.clone(),
                custom.then(|| t.custom_icon.clone()).flatten(),
            ),
            None => return div().size(px(size)).into_any_element(),
        }
    };
    let image = shell
        .update(cx, |shell, _| {
            shell.engine.favicon(&profile, &url, icon.as_deref())
        })
        .or_else(|| crate::engine::bundled::site_icon(&url, theme.dark));
    let shell = shell.read(cx);
    let dim = shell.lifecycle.discarded.contains(tab_id);
    let el: AnyElement = match (custom, image) {
        (Some(custom), _) => custom_icon(&custom, size, None, theme),
        (None, Some(image)) => img(image)
            .size(px(size))
            .rounded(px(if size > 18. { 4. } else { 3. }))
            .into_any_element(),
        (None, None) if url.is_empty() => super::tab_icon::new_tab_mark(size, theme.dark),
        (None, None) => super::tab_icon::fallback(&url, size, theme),
    };
    let mark = crate::page_engines::view::mark(shell, theme, tab_id, size);
    div()
        .relative()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .when(dim, |d| d.opacity(SLEEPING_OPACITY))
        .child(el)
        .children(mark)
        .into_any_element()
}

/// The dragged rows' icon on the drag's card: a folder's own, else its first tab's (a group's without its custom icon).
pub(super) fn ghost_icon(
    shell: &Entity<Shell>,
    theme: &Theme,
    source: &DragSource,
    size: f32,
    cx: &mut App,
) -> AnyElement {
    if let DragSource::Folder(id) = source {
        let icon = shell
            .read(cx)
            .store
            .pinned_folders
            .get(id)
            .and_then(|f| f.icon.clone());
        return custom_icon(
            icon.as_deref().unwrap_or("symbol:folder"),
            size,
            Some(color(&theme.text_tab)),
            theme,
        );
    }
    let first = source.tab_ids(&shell.read(cx).store).into_iter().next();
    match first {
        Some(id) => tab_favicon(
            shell,
            theme,
            &id,
            size,
            !matches!(source, DragSource::Group(_)),
            cx,
        ),
        None => div().size(px(size)).into_any_element(),
    }
}
