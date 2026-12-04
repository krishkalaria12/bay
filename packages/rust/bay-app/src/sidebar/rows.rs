//! Each sidebar row's look and handlers (TabRow.tsx, PinnedGrid.tsx, GroupBlock.tsx, FolderBlock.tsx, SpaceTitle.tsx,
//! Sidebar.tsx PinnedDivider and NewTabRow).

use bay_runtime::sidebar::{DragSource, Row, RowKind, Section};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Div, Entity, Modifiers, MouseButton, Role, SharedString, Stateful,
    WeakEntity, Window, div, img, prelude::*, px, rgb,
};

use super::{DragGhost, SidebarDrag, menus, space_glyph, tab_title};
use crate::app::{Shell, update_store};
use crate::tokens::{group_color, sidebar_tokens};
use crate::window::{BrowserWindow, layout};

const SLEEPING_OPACITY: f32 = 0.45;

/// What every row needs, read once per frame.
pub struct RowContext {
    view: WeakEntity<BrowserWindow>,
    shell: Entity<Shell>,
    window_id: String,
    theme: Theme,
    width: f32,
    active: Option<String>,
    selection: Vec<String>,
    keyboard_row: Option<String>,
    /// The drop's line: before this row, or after it.
    line_before: Option<String>,
    line_after: Option<String>,
    into: Option<String>,
    renaming: Option<String>,
    rename_field: Entity<bay_widgets::text_input::TextInput>,
    /// Tabs whose page is out of memory (asleep): their icons dim.
    asleep: Vec<String>,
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
        let layout = super::sidebar_layout(
            b,
            &view.id,
            None,
            super::inner_width(width) as f64,
            super::field_shown(b, &view.id),
        );
        let (line_before, line_after) = match target.as_ref().and_then(|t| t.gap_before.clone()) {
            Some(tail) if tail.starts_with("tail:") => (None, tail_row(&layout.rows, &tail)),
            other => (other, None),
        };
        let asleep = b
            .tabs
            .values()
            .filter(|t| !t.url.is_empty() && shell.is_asleep(&t.id))
            .map(|t| t.id.clone())
            .collect();
        Self {
            view: cx.entity().downgrade(),
            shell: view.shell.clone(),
            window_id: view.id.clone(),
            theme: theme.clone(),
            width,
            active: b.active_tab_id(&view.id, None),
            selection: b.selection.get(&view.id).cloned().unwrap_or_default(),
            keyboard_row: view.sidebar.keyboard_row.clone(),
            line_before,
            line_after,
            into: target.and_then(|t| t.into),
            renaming: view.sidebar.renaming.clone(),
            rename_field: view.rename_field.clone(),
            asleep,
        }
    }

    pub fn row(&self, r: &Row, window: &mut Window, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let body = match &r.kind {
            RowKind::Tiles {
                ids,
                columns,
                tile_width,
            } => self.tiles(ids, *columns, *tile_width, cx),
            RowKind::SpaceTitle => self.space_title(cx),
            RowKind::Tab(id) => self.tab(r, id, cx),
            RowKind::Split { id, tabs } => self.split(r, id, tabs, cx),
            RowKind::Group { id, collapsed } => self.group(r, id, *collapsed, cx),
            RowKind::Folder { id, collapsed } => self.folder(r, id, *collapsed, cx),
            RowKind::Divider => self.divider(cx),
            RowKind::NewTab => self.new_tab(),
            RowKind::Live(id) => self.live_folder(r, id, cx),
            RowKind::File(file) => {
                let place = crate::mac::files::Place {
                    shell: self.shell.clone(),
                    view: self.view.clone(),
                    window: window.window_handle(),
                    window_id: self.window_id.clone(),
                };
                let keyboard = self.keyboard_row.as_deref() == Some(r.key.as_str());
                crate::mac::files::render(place, file, &self.theme, keyboard)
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
        let view = self.view.clone();
        div()
            .id(SharedString::from(format!("wrap:{}", r.key)))
            .when_some(hover, |d, target| {
                d.on_hover(move |hovered, _, cx| {
                    let target = target.clone();
                    let _ = view.update(cx, |this, cx| this.row_hover(target, row_y, *hovered, cx));
                })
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
                    height: layout::ROW_HEIGHT as f64,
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
            rename_field: (self.renaming.as_deref() == Some(r.key.as_str()))
                .then(|| self.rename_field.clone()),
            strays,
        };
        crate::live::block::render(context, r.height as f32, folder_id, cx)
    }

    fn favicon(&self, tab_id: &str, size: f32, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let (profile, url, icon, custom) = {
            let b = &self.shell.read(cx).store;
            match b.tabs.get(tab_id) {
                Some(t) => (
                    b.engine_profile(&t.space_id),
                    t.url.clone(),
                    t.favicon.clone(),
                    t.custom_icon.clone(),
                ),
                None => return div().size(px(size)).into_any_element(),
            }
        };
        // A tab's own icon (a symbol or an emoji) before its page's.
        if let Some(custom) = custom {
            return space_glyph(Some(&custom), "", size, &self.theme);
        }
        let image = self.shell.update(cx, |shell, _| {
            shell.engine.favicon(&profile, &url, icon.as_deref())
        });
        let dim = self.asleep.iter().any(|a| a == tab_id);
        let el: AnyElement = match image {
            Some(image) => img(image).size(px(size)).rounded(px(3.)).into_any_element(),
            None if url.is_empty() => Icon::new("plus.square.dashed")
                .size(size - 2.)
                .color(color(&self.theme.icon))
                .into_any_element(),
            None => Icon::new("globe")
                .size(size - 2.)
                .color(color(&self.theme.icon))
                .into_any_element(),
        };
        let mark = crate::page_engines::view::mark(self.shell.read(cx), &self.theme, tab_id, size);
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
        .on_drag(drag, move |_, _, _, cx| {
            cx.new(|_| DragGhost {
                title: ghost.0.clone(),
                fill: ghost.1,
                text: ghost.2,
            })
        })
    }

    fn tiles(
        &self,
        ids: &[String],
        columns: usize,
        tile_width: f64,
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
                let (title, away, unread, meeting) = {
                    let b = &self.shell.read(cx).store;
                    let t = b.tabs.get(id);
                    let badges = b
                        .settings
                        .value("unreadBadges")
                        .is_none_or(|v| v.as_bool() != Some(false));
                    (
                        t.map(tab_title).unwrap_or_default(),
                        t.is_some_and(bay_state::store::away_from_pin),
                        t.filter(|_| badges)
                            .and_then(|t| bay_runtime::unread::unread_from_title(&t.url, &t.title)),
                        t.and_then(|t| crate::calendar::badge_text(t, b.now())),
                    )
                };
                let icon = self.favicon(id, 16., cx);
                let icon =
                    crate::media::badged(icon, self.shell.read(cx), id, 16., true, theme.dark);
                let line = self.line_before.as_deref() == Some(format!("t:{id}").as_str());
                let tile = div()
                    .id(SharedString::from(format!("tile:{id}")))
                    .relative()
                    .w(px(tile_width as f32))
                    .h(px(layout::PINNED_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .role(Role::Tab)
                    .aria_label(SharedString::from(title.clone()))
                    .when(selected, |t| {
                        t.bg(color(&theme.pinned_selected_fill))
                            .border(px(1.))
                            .border_color(color(&theme.pinned_selected_rim))
                            .shadow_sm()
                    })
                    .when(!selected, |t| {
                        t.bg(color(&theme.pinned_resting))
                            .border(px(1.))
                            .border_color(color(&theme.pinned_resting_stroke))
                            .hover(|t| t.bg(color(&theme.tab_hover)))
                    })
                    .when(multi && !selected, |t| t.border_color(color(&theme.accent)))
                    .when(keyboard, |t| t.border(px(2.)).border_color(accent))
                    .child(icon)
                    .when(away, |t| {
                        // Away from its pinned page: a badge to go back (PinnedGrid's back-to-pin badge).
                        t.child(
                            div()
                                .absolute()
                                .top(px(4.))
                                .right(px(4.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(color(&theme.text_secondary)),
                        )
                    })
                    .when_some(unread, |t, unread| {
                        t.child(unread_badge(unread, away, theme.dark))
                    })
                    .when_some(meeting, |t, text| {
                        t.child(crate::calendar::preview::badge(text, theme))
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
                self.tab_handlers(tile, id, &title, true).into_any_element()
            })
            .collect();
        let tail = self.line_after.as_deref() == Some("tiles");
        div()
            .flex()
            .flex_wrap()
            .gap(px(bay_runtime::sidebar::TILE_GAP as f32))
            .children(cells)
            .when(tail, |d| {
                d.child(div().w(px(2.)).h(px(layout::PINNED_HEIGHT)).bg(accent))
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
            .h(px(layout::ROW_HEIGHT))
            .pl(px(8.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(10.))
            .hover(|d| d.bg(color(&theme.tab_hover)))
            .role(Role::Button)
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
                    .child(space_glyph(icon.as_deref(), &name, 16., theme)),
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
                    .child(SharedString::from(name.clone())),
            )
            .child(
                Icon::new(if folded {
                    "chevron.right"
                } else {
                    "chevron.down"
                })
                .size(9.)
                .color(color(&theme.text_secondary)),
            )
            .child(
                div()
                    .id("space-menu")
                    .w(px(26.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .hover(|d| d.bg(color(&theme.toolbar_hover)))
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!("{name} menu")))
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

    fn row_frame(&self, key: &str, selected: bool) -> Stateful<Div> {
        let theme = &self.theme;
        let keyboard = self.keyboard_row.as_deref() == Some(key);
        let into = self.into.as_deref().is_some_and(|i| key.ends_with(i));
        div()
            .id(SharedString::from(key.to_owned()))
            .group("row")
            .h(px(layout::ROW_HEIGHT))
            .w_full()
            .pl(px(9.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(10.))
            .text_size(px(13.))
            .text_color(color(&theme.text_tab))
            .when(selected, |row| {
                row.bg(color(&theme.tab_selected))
                    .text_color(color(&theme.tab_selected_text))
                    .border(px(0.5))
                    .border_color(color(&theme.tab_selected_border[0]))
                    .shadow_sm()
            })
            .when(!selected && key != "new-tab", |row| {
                row.hover(|row| row.bg(color(&theme.tab_hover)))
                    .active(|row| row.bg(color(&theme.tab_pressed)))
            })
            .when(into, |row| row.bg(color(&theme.tab_pressed)))
            .when(keyboard, |row| {
                row.border(px(2.)).border_color(color(&theme.accent))
            })
    }

    fn tab(&self, r: &Row, tab_id: &str, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let theme = &self.theme;
        let (tab, live) = {
            let b = &self.shell.read(cx).store;
            match b.tabs.get(tab_id) {
                Some(t) => (t.clone(), b.live.get(tab_id).cloned().unwrap_or_default()),
                None => return div().into_any_element(),
            }
        };
        let title = tab_title(&tab);
        let selected = self.active.as_deref() == Some(tab_id);
        let multi = !selected && self.selection.iter().any(|s| s == tab_id);
        let renaming = self.renaming.as_deref() == Some(r.key.as_str());
        let icon = self.favicon(tab_id, 16., cx);
        let icon = crate::media::badged(icon, self.shell.read(cx), tab_id, 16., true, theme.dark);
        let (close_symbol, close_label) = match (tab.is_row(), tab.is_unloaded()) {
            (false, _) => ("xmark", "Close Tab"),
            (true, true) => ("xmark", "Remove Pinned Tab"),
            (true, false) => ("minus", "Unload Tab"),
        };
        let (close, mute) = (self.shell.clone(), self.shell.clone());
        let (t_close, t_mute) = (tab.id.clone(), tab.id.clone());
        let unloaded = tab.is_row() && tab.is_unloaded();
        let tokens = sidebar_tokens(theme.dark);
        let frame = self
            .row_frame(&r.key, selected)
            .role(Role::Tab)
            .aria_label(SharedString::from(title.clone()))
            .when(multi, |row| {
                row.bg(tokens.separator)
                    .border(px(0.5))
                    .border_color(tokens.separator)
            })
            .child(icon)
            .when(live.playing_audio || tab.muted, |row| {
                row.child(
                    div()
                        .id(SharedString::from(format!("mute:{tab_id}")))
                        .ml(px(2.))
                        .tooltip(bay_widgets::tooltip(if tab.muted {
                            "Unmute Site"
                        } else {
                            "Mute Site"
                        }))
                        .child(
                            Icon::new(if tab.muted {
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
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                label(&title).into_any_element()
            })
            .when(live.is_loading && !renaming, |row| {
                row.child(
                    div().group_hover("row", |d| d.invisible()).child(
                        Icon::new("circle.dotted")
                            .size(12.)
                            .color(color(&theme.text_secondary)),
                    ),
                )
            })
            .when(!renaming, |row| {
                row.child(
                    div()
                        .id(SharedString::from(format!("close:{tab_id}")))
                        .size(px(22.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .invisible()
                        .group_hover("row", |b| b.visible())
                        .hover(|b| b.bg(color(&theme.toolbar_hover)))
                        .role(Role::Button)
                        .aria_label(close_label)
                        .child(
                            Icon::new(close_symbol)
                                .size(10.)
                                .weight(600)
                                .color(color(&theme.icon)),
                        )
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
                        }),
                )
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
        let names: Vec<(String, AnyElement)> = tabs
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
                (name, self.favicon(t, 14., cx))
            })
            .collect();
        let title = names
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        let first = tabs.first().cloned().unwrap_or_default();
        let (shell, w) = (self.shell.clone(), self.window_id.clone());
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
        let mut row = self
            .row_frame(&r.key, selected)
            .role(Role::Tab)
            .aria_label(SharedString::from(title));
        for (i, (name, icon)) in names.into_iter().enumerate() {
            if i > 0 {
                row = row.child(div().w(px(1.)).h(px(14.)).bg(color(&theme.divider)));
            }
            row = row.child(icon).child(label(&name));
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
        .on_drag(drag, move |_, _, _, cx| {
            cx.new(|_| DragGhost {
                title: ghost.0.clone(),
                fill: ghost.1,
                text: ghost.2,
            })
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
        let tokens_title = if theme.dark {
            rgb(0xffffff)
        } else {
            rgb(0x000000)
        };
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
            (Some(icon), _) => space_glyph(Some(&icon), &name, 16., theme),
            (None, Some(first)) => self.favicon(&first, 16., cx),
            _ => div().w(px(16.)).into_any_element(),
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
            .aria_label(SharedString::from(format!(
                "{name}, {}",
                if collapsed { "collapsed" } else { "expanded" }
            )))
            .child(leading)
            .child(if renaming {
                div()
                    .flex_1()
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(name_color)
                            .child(SharedString::from(name.clone())),
                    )
                    .child(
                        div().opacity(0.5).child(
                            Icon::new(if collapsed {
                                "chevron.right"
                            } else {
                                "chevron.down"
                            })
                            .size(9.)
                            .weight(600)
                            .color(name_color),
                        ),
                    )
                    .into_any_element()
            })
            .child(
                div()
                    .id(SharedString::from(format!("close-group:{group_id}")))
                    .size(px(22.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .invisible()
                    .group_hover("row", |b| b.visible())
                    .hover(|b| b.bg(color(&theme.toolbar_hover)))
                    .role(Role::Button)
                    .aria_label("Close Group")
                    .child(
                        Icon::new("xmark")
                            .size(10.)
                            .weight(600)
                            .color(color(&theme.icon)),
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let (g, w) = (g2.clone(), w2.clone());
                        update_store(&close, cx, |b| {
                            b.record_sidebar_edit(Some(&w), |b| b.close_group(&g))
                        });
                    }),
            )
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
            .on_drag(drag, move |_, _, _, cx| {
                cx.new(|_| DragGhost {
                    title: ghost.0.clone(),
                    fill: ghost.1,
                    text: ghost.2,
                })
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
        let leading = match icon {
            Some(icon) => space_glyph(Some(&icon), &name, 16., theme),
            None => Icon::new(if collapsed { "folder" } else { "folder.fill" })
                .size(14.)
                .color(color(&theme.icon))
                .into_any_element(),
        };
        let (toggle, menu) = (self.shell.clone(), self.shell.clone());
        let (f1, f2) = (folder_id.to_owned(), folder_id.to_owned());
        let w1 = self.window_id.clone();
        let rename_view = self.view.clone();
        let key = r.key.clone();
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
            .aria_label(SharedString::from(format!(
                "{name}, {}",
                if collapsed { "collapsed" } else { "expanded" }
            )))
            .child(
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(leading),
            )
            .child(if renaming {
                div()
                    .flex_1()
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                label(&name).into_any_element()
            })
            .child(
                Icon::new(if collapsed {
                    "chevron.right"
                } else {
                    "chevron.down"
                })
                .size(9.)
                .color(color(&theme.text_secondary)),
            )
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
            .on_drag(drag, move |_, _, _, cx| {
                cx.new(|_| DragGhost {
                    title: ghost.0.clone(),
                    fill: ghost.1,
                    text: ghost.2,
                })
            })
            .into_any_element()
    }

    /// The line under the Pinned section, and Clear at its end: today's tabs closed (Arc's).
    fn divider(&self, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let theme = &self.theme;
        let tokens = sidebar_tokens(theme.dark);
        let has_list = {
            let b = &self.shell.read(cx).store;
            !b.sidebar_entries(&self.window_id, None).list.is_empty()
        };
        let shell = self.shell.clone();
        let w = self.window_id.clone();
        div()
            .id("pinned-divider")
            .group("divider")
            .h_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .child(div().flex_1().h(px(1.)).bg(tokens.separator))
            .when(has_list, |d| {
                d.child(
                    div()
                        .id("clear-tabs")
                        .text_size(px(11.))
                        .text_color(color(&theme.text_tertiary))
                        .invisible()
                        .group_hover("divider", |d| d.visible())
                        .hover(|d| d.text_color(color(&theme.text_secondary)))
                        .role(Role::Button)
                        .aria_label("Clear")
                        .child("Clear")
                        .on_click(move |_, _, cx| {
                            let w = w.clone();
                            update_store(&shell, cx, |b| {
                                b.record_sidebar_edit(Some(&w), |b| {
                                    let all: Vec<String> = b
                                        .view_tab_ids(&w, None)
                                        .into_iter()
                                        .filter(|id| !b.in_pinned_container(id))
                                        .collect();
                                    b.close_tabs(&all);
                                })
                            });
                        }),
                )
            })
            .into_any_element()
    }

    fn new_tab(&self) -> AnyElement {
        let tokens = sidebar_tokens(self.theme.dark);
        let (shell, w) = (self.shell.clone(), self.window_id.clone());
        let _ = self.width;
        self.row_frame("new-tab", false)
            .text_color(tokens.new_tab_label)
            .hover(|row| {
                row.bg(tokens.new_tab_hover)
                    .text_color(tokens.new_tab_label_hover)
            })
            .role(Role::Button)
            .aria_label("New Tab")
            .child(
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new("plus").size(14.).color(tokens.new_tab_icon)),
            )
            .child(label("New Tab"))
            .on_click(move |_, _, cx| {
                let w = w.clone();
                update_store(&shell, cx, |b| b.open_new_tab_panel(&w, None));
            })
            .into_any_element()
    }
}

/// The row a drop at a section's end draws its line under.
fn tail_row(rows: &[Row], tail: &str) -> Option<String> {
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

fn label(text: &str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(SharedString::from(text.to_owned()))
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
