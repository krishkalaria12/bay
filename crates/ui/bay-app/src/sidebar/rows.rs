//! Each sidebar row's look and handlers (TabRow.tsx, PinnedGrid.tsx, GroupBlock.tsx, FolderBlock.tsx, SpaceTitle.tsx,
//! Sidebar.tsx PinnedDivider and NewTabRow).

use bay_runtime::mods::SidebarLook;
use bay_runtime::sidebar::{DragSource, Row, RowKind, Section};
use bay_runtime::site::address::own_page;
use bay_runtime::unread::Unread;
use bay_state::model::Tab;
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{
    IconButton, IconButtonSize, Ring, Spinner, even_digits, ink, raised, shadow, shine, text,
    typed_larger,
};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Div, Entity, Modifiers, MouseButton, Role, SharedString, Stateful,
    WeakEntity, Window, div, img, prelude::*, px, rgb,
};

use super::{
    CONTROL, KeyboardControl, LEAD, SidebarDrag, TITLE_GAP, TRAIL, menus, space_glyph, tab_title,
};
use crate::app::{Shell, update_store};
use crate::live::block::SelectedRow;
use crate::window::BrowserWindow;
use bay_widgets::tokens::group_color;

/// How large a mod makes the icon in a tile, comfortable and compact. A tile's badges keep their corners.
const LARGE_ICON: [f32; 2] = [22., 18.];
const SLEEPING_OPACITY: f32 = 0.45;
/// A title's box at Bay's own text size. The fading label draws its text in the middle of it.
const TITLE_HEIGHT: f32 = 18.;
/// What a row shows at its end while it's loading.
const LOADING: f32 = 12.;
/// A tile's corner: the shown tile's picture is drawn with it (DockSelectionView.swift).
pub(super) const TILE_CORNER: f32 = 10.;
/// How thick the shown tile's ring and the keyboard's outline are.
const RING: f32 = 2.;
/// The way back to its pinned page, on a tile.
const BACK: f32 = 14.;
/// The line a drop lands on.
const DROP_LINE: f32 = 2.;

/// What every row needs, read once per frame.
pub struct RowContext<'a> {
    view: WeakEntity<BrowserWindow>,
    shell: Entity<Shell>,
    pub(super) window_id: String,
    /// Another space than the window's (a neighbour the pager shows).
    space_id: Option<String>,
    theme: &'a Theme,
    pub(super) roles: Roles,
    card: SelectedRow,
    /// What the mods that are on ask of this window (worked out when they change).
    look: SidebarLook,
    metrics: bay_runtime::sidebar::Metrics,
    show_reading_progress: bool,
    active: Option<String>,
    selection: Vec<String>,
    /// The row the keyboard is on, and whether it's on the row itself rather than on a button in it.
    keyboard_row: Option<String>,
    keyboard_pane: Option<String>,
    keyboard_here: bool,
    /// The drop's line: before this row, or after it.
    line_before: Option<String>,
    line_after: Option<String>,
    into: Option<String>,
    pub(super) renaming: Option<String>,
    rename_field: Entity<bay_widgets::text_input::TextInput>,
    folds: std::collections::HashMap<String, f64>,
    highlights: std::collections::HashMap<String, bay_runtime::sidebar_rows::Highlight>,
    hovered_tile: Option<String>,
    pressed_tile: Option<String>,
    badges: bay_runtime::sidebar_tiles::Badges,
    drag: bay_runtime::sidebar_drag::Motion,
}

impl<'a> RowContext<'a> {
    pub fn new(
        view: &BrowserWindow,
        theme: &'a Theme,
        layout: &bay_runtime::sidebar::SidebarLayout,
        cx: &mut Context<BrowserWindow>,
    ) -> Self {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let target = view.sidebar.target.clone();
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
        let roles = theme.roles(Ground::Window);
        let look = crate::plugins::mods::look(b, &view.id);
        Self {
            view: cx.entity().downgrade(),
            shell: view.shell.clone(),
            window_id: view.id.clone(),
            space_id: None,
            theme,
            card: SelectedRow::new(theme, &roles).striped(look.stripe, &roles),
            look,
            roles,
            metrics: bay_runtime::sidebar::metrics(b),
            show_reading_progress: b.settings.show_sidebar_reading_progress(),
            active,
            selection: b.selection.get(&view.id).cloned().unwrap_or_default(),
            keyboard_row: view.sidebar.keyboard_row.clone(),
            keyboard_pane: view.sidebar.keyboard_pane.clone(),
            keyboard_here: view.sidebar.keyboard_here,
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
        // The keyboard is on the window's own space, whose title and New Tab have the same keys.
        self.keyboard_row = None;
        self
    }

    /// Whether the keyboard is on the row, or on a button in it.
    fn has_keyboard(&self, key: &str) -> bool {
        self.keyboard_row.as_deref() == Some(key)
    }

    /// Whether the keyboard is on the row itself, which is outlined.
    fn is_outlined(&self, key: &str) -> bool {
        self.keyboard_here && self.has_keyboard(key)
    }

    /// The corner of a row's fill, its outline and what's drawn along them.
    fn corner(&self) -> f32 {
        let most = self.metrics.row as f32 / 2.;
        let asked = self.look.radius.map(f32::from);
        asked.map_or(corner::CONTROL, |radius| radius.min(most))
    }

    /// `role`'s text at the size a mod asks of the sidebar's names.
    fn typed<E: Styled>(&self, element: E, role: TextRole) -> E {
        typed_larger(element, role, self.look.text.step())
    }

    /// A title's box, which a mod's larger text makes taller.
    fn title_height(&self) -> f32 {
        TITLE_HEIGHT + self.look.text.step().max(0.)
    }

    /// A row's title (FadeLabel), fading at its end rather than cut with "…".
    fn label(&self, text: &str) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .h(px(self.title_height()))
            .ml(px(TITLE_GAP))
            .child(crate::site::fade_text_over(text.to_owned(), 24.))
    }

    /// A group's or folder's name (GroupBlock.tsx, FolderBlock.tsx), as wide as its text with 8 more for its fade, then a
    /// chevron that turns with the fold (∨ open, › closed). An empty folder has none.
    fn named_chevron(
        &self,
        name: &str,
        role: TextRole,
        name_ink: gpui::Rgba,
        chevron_ink: gpui::Rgba,
        open: f64,
        chevron: bool,
    ) -> Div {
        self.typed(div(), role)
            .flex_1()
            .min_w_0()
            .h(px(self.title_height()))
            .ml(px(TITLE_GAP))
            .flex()
            .items_center()
            .child(
                // As wide as its (hidden) text; the fading label draws over it and the 8 after.
                div()
                    .relative()
                    .flex_shrink(1.)
                    .min_w_0()
                    .pr(px(space::SMALL))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(name_ink)
                    .child(div().invisible().child(SharedString::from(name.to_owned())))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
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
                        .child(self::chevron(open, chevron_ink)),
                )
            })
    }

    /// Whether a mod fades the tab's row: one whose site isn't in memory (Bay draws its own pages itself), that isn't
    /// shown, and only while text may be faint.
    fn is_muted(&self, tab_id: &str, selected: bool, cx: &App) -> bool {
        if !self.look.muted || selected || self.roles.contrast {
            return false;
        }
        let shell = self.shell.read(cx);
        let tab = shell.store.tabs.get(tab_id);
        tab.is_some_and(|t| !t.url.is_empty() && own_page(&t.url).is_none())
            && shell.is_asleep(tab_id)
    }

    /// The outline of what the keyboard is on, along its inside: what the rows are in would cut one round them off.
    fn outline(&self, radius: f32, inset: f32) -> Div {
        div()
            .absolute()
            .inset(px(inset))
            .rounded(px(corner::nested(radius, inset)))
            .border(px(RING))
            .border_color(ink(self.roles.accent))
            .pointer_events_none()
    }

    /// The line a drop lands on.
    fn drop_line(&self) -> Div {
        div()
            .absolute()
            .bg(ink(self.roles.accent))
            .pointer_events_none()
    }

    pub fn row(&self, r: &Row, window: &mut Window, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let body = match &r.kind {
            RowKind::Tiles {
                ids, tile_width, ..
            } => self.tiles(ids, *tile_width, cx),
            RowKind::SpaceTitle => self.space_title(cx),
            RowKind::Tab(id) => self.tab(r, id, 0., cx),
            RowKind::Split { tabs, .. } => self.split(r, tabs, cx),
            RowKind::Group { id, collapsed } => self.group(r, id, *collapsed, cx),
            RowKind::Folder {
                id,
                collapsed,
                empty,
            } => self.folder(r, id, *collapsed, *empty, cx),
            RowKind::EmptyFolder => div()
                .h(px(self.metrics.row as f32))
                .pl(px(LEAD))
                .flex()
                .items_center()
                .child(text(
                    TextRole::Body,
                    self.roles.text_faint,
                    "Drag tabs here",
                ))
                .into_any_element(),
            RowKind::Divider { parts } => crate::tidy::divider::divider(
                &self.shell,
                &self.window_id,
                self.space_id.as_deref(),
                *parts,
                &self.roles,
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
                let keyboard = self.is_outlined(&r.key);
                crate::desktop::files::render(
                    place,
                    file,
                    &self.roles,
                    self.look.text.step(),
                    keyboard,
                )
            }
        };
        let hover = match &r.kind {
            RowKind::Tab(id) => Some(super::hover::HoverTarget::Tab(id.clone())),
            RowKind::Folder {
                id,
                collapsed: true,
                ..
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
                    self.drop_line()
                        .left(px(r.indent as f32))
                        .right_0()
                        .top(px(-DROP_LINE))
                        .h(px(DROP_LINE)),
                )
            })
            .when(self.line_after.as_deref() == Some(r.key.as_str()), |d| {
                d.child(
                    self.drop_line()
                        .left(px(r.indent as f32))
                        .right_0()
                        .bottom(px(-DROP_LINE))
                        .h(px(DROP_LINE)),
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
        let image = (tab.custom_icon.is_none())
            .then(|| {
                let favicon = tab.favicon.as_deref();
                page_icon(
                    &self.shell,
                    &tab.space_id,
                    &tab.url,
                    favicon,
                    self.theme.dark,
                    cx,
                )
            })
            .flatten();
        let custom = tab.custom_icon.as_deref();
        let icon = icon_for(
            custom,
            image,
            &tab.url,
            self.metrics.icon as f32,
            false,
            self.theme,
        );
        self.row_frame(&format!("closing:{}", tab.id), active)
            .pointer_events_none()
            .child(icon)
            .child(self.label(&tab_title(tab)))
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
                let el = self.tab(&row, &tab, crate::live::block::INSET, cx);
                (tab, el)
            })
            .collect();
        let view = self.view.clone();
        let context = crate::live::block::BlockContext {
            hover: std::rc::Rc::new(move |key, y, hovered, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.row_hover(super::hover::HoverTarget::Live(key), y, hovered, cx)
                });
            }),
            host: crate::live::host(cx),
            window_id: self.window_id.clone(),
            theme: (*self.theme).clone(),
            roles: self.roles,
            selected: self.card,
            row_y: r.y as f32,
            keyboard_row: self.keyboard_row.clone().filter(|_| self.keyboard_here),
            rename_field: (self.renaming.as_deref() == Some(r.key.as_str()))
                .then(|| self.rename_field.clone()),
            strays,
            text_step: self.look.text.step(),
        };
        crate::live::block::render(context, r.height as f32, folder_id, cx)
    }

    /// The tab's icon at the rows' icon size.
    fn favicon(&self, tab_id: &str, cx: &mut Context<BrowserWindow>) -> AnyElement {
        self.sized_favicon(tab_id, self.metrics.icon as f32, false, cx)
    }

    fn sized_favicon(
        &self,
        tab_id: &str,
        size: f32,
        gray: bool,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        inked_favicon(&self.shell, self.theme, tab_id, size, true, gray, cx)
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
        let (click, close, menu) = (self.shell.clone(), self.shell.clone(), self.shell.clone());
        let (press, pressed) = (self.shell.clone(), tab_id.to_owned());
        let (w1, w2) = (self.window_id.clone(), self.window_id.clone());
        let view = self.view.clone();
        let (t1, t2, t3) = (tab_id.to_owned(), tab_id.to_owned(), tab_id.to_owned());
        let ids = if self.selection.iter().any(|s| s == tab_id) && self.selection.len() > 1 {
            self.selection.clone()
        } else {
            vec![tab_id.to_owned()]
        };
        let el = el
            .on_click(move |event, window, cx| {
                if event.click_count() == 2 {
                    start_rename(&view, &format!("t:{t1}"), window, cx);
                    return;
                }
                click_tab(&click, &w1, &t1, event.modifiers(), cx);
            })
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                press_tab(&press, &pressed, event, window, cx);
            })
            .on_mouse_down(MouseButton::Middle, move |_, _, cx| {
                update_store(&close, cx, |b| b.close_tab(&t2));
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                menus::tab_menu(&menu, &w2, &t3, cx);
            });
        let source = DragSource::Tabs {
            ids,
            tile,
            split: false,
        };
        self.draggable(el, source, title)
    }

    /// Drags the row (or tile) as `source`, the card under the pointer named `title`.
    fn draggable(&self, el: Stateful<Div>, source: DragSource, title: &str) -> Stateful<Div> {
        let (shell, view) = (self.shell.clone(), self.view.clone());
        let window_id = self.window_id.clone();
        let title = SharedString::from(title.to_owned());
        let tile = matches!(source, DragSource::Tabs { tile: true, .. });
        let drag = SidebarDrag {
            source,
            window_id: self.window_id.clone(),
        };
        el.drag_threshold(4.)
            .on_drag(drag, move |drag, grab, window, cx| {
                if tile {
                    let _ = view.update(cx, |view, cx| {
                        view.sidebar.pressed_tile = None;
                        cx.notify();
                    });
                }
                crate::motion::prepare_drag(shell.read(cx), &window_id, window);
                super::drag_motion::begin(&view, drag, grab, title.clone(), window, cx)
            })
    }

    fn tiles(
        &self,
        ids: &[String],
        tile_width: f64,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let cells: Vec<AnyElement> = ids.iter().map(|id| self.tile(id, tile_width, cx)).collect();
        let tail = self.line_after.as_deref() == Some("tiles");
        div()
            .flex()
            .flex_wrap()
            .gap(px(bay_runtime::sidebar::TILE_GAP as f32))
            .children(cells)
            .when(tail, |d| {
                d.child(
                    div()
                        .w(px(DROP_LINE))
                        .h(px(self.metrics.tile as f32))
                        .bg(ink(self.roles.accent)),
                )
            })
            .into_any_element()
    }

    /// A pinned tab's tile. The shown one is in a ring; the others rest on a faint fill and an edge. A glass window's
    /// are painted too, since the frame under them is the glass: clearer, with light along their top.
    fn tile(&self, id: &str, tile_width: f64, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let (theme, r) = (self.theme, &self.roles);
        let key = format!("t:{id}");
        let height = self.metrics.tile as f32;
        let selected = self.active.as_deref() == Some(id);
        let multi = self.selection.iter().any(|s| s == id);
        let (title, spoken, away, unread, meeting, sound) = {
            let shell = self.shell.read(cx);
            let b = &shell.store;
            let t = b.tabs.get(id);
            let unread = t.and_then(|t| unread_of(b, t));
            (
                t.map(tab_title).unwrap_or_default(),
                t.map(|t| spoken_name(shell, t, unread.as_ref()))
                    .unwrap_or_default(),
                t.is_some_and(bay_state::store::away_from_pin),
                unread,
                t.and_then(|t| crate::calendar::badge_text(t, b.now())),
                t.and_then(|t| sound_mark(b, t, r)),
            )
        };
        let hovered = self.hovered_tile.as_deref() == Some(id);
        let pressed = self.pressed_tile.as_deref() == Some(id);
        let badge = self.badges.value(id, crate::motion::now()) as f32;
        let picture = selected
            .then(|| self.selected_tile(id, tile_width as f32, cx))
            .flatten();
        let icon_size = self.tile_icon();
        let icon = self.sized_favicon(id, icon_size, false, cx);
        let icon = crate::media::badged(
            icon,
            &self.shell.read(cx).media.state,
            id,
            icon_size,
            Some(r),
        );
        // A one-color icon is in the picture already, in white.
        let icon = match &picture {
            Some((_, true)) => None,
            _ => Some(icon),
        };
        let ring = if r.contrast {
            ink(r.icon)
        } else {
            gpui::white().into()
        };
        let (hover, press) = (ink(r.control_hover), ink(r.control_pressed));
        let (back_window, back_tab) = (self.window_id.clone(), id.to_owned());
        let tile = div()
            .id(SharedString::from(format!("tile:{id}")))
            .group("tile")
            .relative()
            .w(px(tile_width as f32))
            .h(px(height))
            .rounded(px(TILE_CORNER))
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Tab)
            .aria_selected(selected)
            .aria_label(SharedString::from(spoken))
            .when(self.is_outlined(&key), |t| t.aria_active_descendant())
            .when(selected && picture.is_none(), |t| t.bg(self.card.fill))
            .when(selected && r.shine.is_some(), |t| {
                t.shadow(shadow(Depth::Knob, theme.dark))
            })
            .when(!selected, |t| {
                t.bg(ink(if multi { r.selected } else { r.control }))
                    .border(px(if multi { 1. } else { 0.5 }))
                    .border_color(ink(if multi { r.mark_edge } else { r.control_edge }))
                    .shadow(shine(r))
                    .hover(move |t| t.bg(hover))
                    .active(move |t| t.bg(press))
            })
            .children(picture.map(|(image, _)| {
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(TILE_CORNER))
                    .overflow_hidden()
                    .child(img(image).size_full())
                    .pointer_events_none()
            }))
            .children(icon)
            .when(selected, |t| {
                t.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(TILE_CORNER))
                        .border(px(RING))
                        .border_color(ring)
                        .pointer_events_none(),
                )
            })
            .children(self.driven_ring(id, TILE_CORNER, cx))
            .when(self.is_outlined(&key), |t| {
                t.child(self.outline(TILE_CORNER, if selected { 2. * RING } else { 0. }))
            })
            .when(away || badge.abs() > 0.001, |t| {
                // Away from its pinned page: the way back, in the top right (PinnedGrid's back-to-pin badge).
                t.child(
                    own_press(div())
                        .id(SharedString::from(format!("back-to-pin:{id}")))
                        .absolute()
                        .top(px(3.))
                        .right(px(3.))
                        .size(px(BACK))
                        .opacity(badge.clamp(0., 1.))
                        .scale((0.4 + 0.6 * badge).max(0.01))
                        .when(!away, |d| d.pointer_events_none())
                        .rounded_full()
                        .bg(ink(r.action))
                        .flex()
                        .items_center()
                        .justify_center()
                        .role(Role::Button)
                        .when(self.has_keyboard(&key), |d| {
                            d.keyboard_stop(Ring::Around(BACK / 2.), r)
                        })
                        .aria_label("Back to Pinned URL")
                        .tooltip(bay_widgets::tooltip(bay_widgets::tokens::hint(
                            "Back to Pinned URL (⌘↩)",
                            "Back to Pinned URL (Ctrl+Enter)",
                        )))
                        .child(
                            Icon::new("arrow.uturn.backward")
                                .size(7.)
                                .weight(700)
                                .color(ink(r.on_action)),
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            crate::prompts::pin_home(&back_tab, &back_window, cx);
                        }),
                )
            })
            .when_some(unread, |t, unread| t.child(unread_badge(unread, away, r)))
            .when_some(meeting, |t, text| {
                t.child(crate::calendar::preview::badge(text, theme))
            })
            .children(sound)
            .when(self.line_before.as_deref() == Some(key.as_str()), |t| {
                t.child(
                    self.drop_line()
                        .left(px(-4.))
                        .top(px(4.))
                        .bottom(px(4.))
                        .w(px(DROP_LINE)),
                )
            });
        let tile_view = self.view.clone();
        let hover_id = id.to_owned();
        let press_view = self.view.clone();
        let press_id = id.to_owned();
        let tile = tile
            .child(super::hover::tile_anchor(&self.window_id, id))
            .on_hover(move |hovered, _, cx| {
                let _ = tile_view.update(cx, |view, cx| {
                    if *hovered {
                        view.sidebar.hovered_tile = Some(hover_id.clone());
                    } else if view.sidebar.hovered_tile.as_ref() == Some(&hover_id) {
                        view.sidebar.hovered_tile = None;
                    }
                    view.tile_hover(&hover_id, *hovered, cx);
                    cx.notify();
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = press_view.update(cx, |view, cx| {
                    view.sidebar.pressed_tile = Some(press_id.clone());
                    cx.notify();
                });
            });
        super::dev::record(
            || serde_json::json!({"kind":"tile", "window":self.window_id,"tab":id,"at":crate::motion::now(),"away":away,"badge":badge,"selected":selected,"hovered":hovered,"pressed":pressed}),
        );
        let cell = self.drag.cell(&key, tile_width, crate::motion::now());
        div()
            .relative()
            .flex_none()
            .w(px(cell.width as f32))
            .h(px(height))
            .ml(px(cell.lead as f32))
            .mr(px(if cell.source { -6. } else { 0. }))
            .overflow_hidden()
            .opacity(if cell.source { 0. } else { 1. })
            .child(self.tab_handlers(tile, id, &title, true))
            .child(super::drag_motion::anchor(
                &self.window_id,
                &key,
                0.,
                0.,
                0.,
            ))
            .into_any_element()
    }

    /// How large a tile's icon is.
    fn tile_icon(&self) -> f32 {
        let compact = self.metrics.tile < bay_runtime::sidebar::PINNED_HEIGHT;
        if self.look.large_essentials {
            LARGE_ICON[usize::from(compact)]
        } else {
            self.metrics.icon as f32
        }
    }

    /// The shown tile in its icon's colors, and whether its icon is in it already.
    fn selected_tile(
        &self,
        id: &str,
        width: f32,
        cx: &mut Context<BrowserWindow>,
    ) -> Option<(crate::engine::Favicon, bool)> {
        let store = &self.shell.read(cx).store;
        if bay_runtime::tab_icon::show_globe(store, id) {
            return None;
        }
        let tab = store.tabs.get(id).cloned()?;
        if super::tab_icon::pull_request(&tab).is_some() {
            return None;
        }
        let custom = tab.custom_icon.as_deref();
        let emoji = custom.filter(|icon| !icon.starts_with("symbol:"));
        let image = custom
            .is_none()
            .then(|| {
                page_icon(
                    &self.shell,
                    &tab.space_id,
                    &tab.url,
                    tab.favicon.as_deref(),
                    self.theme.dark,
                    cx,
                )
            })
            .flatten();
        let height = self.metrics.tile as f32;
        // Bay's own size is the picture's, at either density.
        let icon = if self.look.large_essentials {
            self.tile_icon()
        } else {
            super::tiles::ICON
        };
        super::tiles::selected(emoji, image, width, height, icon, self.theme)
    }

    fn space_title(&self, cx: &mut Context<BrowserWindow>) -> AnyElement {
        let r = &self.roles;
        let (space, name, icon, folded) = {
            let b = &self.shell.read(cx).store;
            let space = self
                .space_id
                .as_ref()
                .or_else(|| b.windows.get(&self.window_id).map(|w| &w.space_id))
                .and_then(|id| b.spaces.get(id));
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
        let (hovered, pressed) = (ink(r.hovered), ink(r.selected));
        let size = self.metrics.icon as f32;
        let open = self
            .folds
            .get("fold:pinned")
            .copied()
            .unwrap_or(if folded { 0. } else { 1. });
        div()
            .id("space-title")
            .relative()
            .h(px(self.metrics.row as f32))
            .pl(px(LEAD))
            .pr(px(TRAIL))
            .flex()
            .items_center()
            .rounded(px(self.corner()))
            .hover(move |d| d.bg(hovered))
            .active(move |d| d.bg(pressed))
            .role(Role::Button)
            .when(self.is_outlined("space-title"), |d| {
                d.aria_active_descendant()
                    .child(self.outline(self.corner(), 0.))
            })
            .aria_label(SharedString::from(format!(
                "{} {name}",
                if folded { "Expand" } else { "Collapse" }
            )))
            .child(
                div()
                    .size(px(size))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(space_glyph(icon.as_deref(), &name, size - 2., self.theme)),
            )
            .child(self.named_chevron(
                &name,
                TextRole::Section,
                ink(r.text),
                ink(r.icon),
                open,
                true,
            ))
            .child(
                IconButton::new("space-menu", "ellipsis", "Space menu", r)
                    .size(IconButtonSize::Small)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        menus::space_menu(&menu, &w_menu, &s2, cx);
                    }),
            )
            .on_click(move |_, _, cx| {
                update_store(&fold, cx, |b| {
                    b.record_sidebar_edit(Some(&w), |b| fold_space(b, &s1, !folded))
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

    /// The ring of a tab a command or agent works in.
    fn driven_ring(&self, tab_id: &str, radius: f32, cx: &App) -> Option<AnyElement> {
        let chrome_tab = self.shell.read(cx).page_facts(tab_id).chrome_tab;
        crate::cli::driven_ring(chrome_tab, radius, self.theme, cx)
    }

    /// A row's surface (TabRow.tsx TabRowBody's Surface), its fill by state.
    fn row_frame(&self, key: &str, selected: bool) -> Stateful<Div> {
        let r = &self.roles;
        let into = self.into.as_deref().is_some_and(|i| key.ends_with(i));
        let outlined = self.is_outlined(key);
        let (hovered, pressed) = (ink(r.hovered), ink(r.selected));
        let radius = self.corner();
        // "New Tab" is fainter than the tabs' names until it's pointed at.
        let bright = (key == "new-tab").then(|| ink(r.text));
        self.typed(div(), TextRole::Body)
            .id(SharedString::from(key.to_owned()))
            .group("row")
            .relative()
            .h(px(self.metrics.row as f32))
            .w_full()
            .pl(px(LEAD))
            .pr(px(TRAIL))
            .flex()
            .items_center()
            .rounded(px(radius))
            .text_color(if selected {
                self.card.text
            } else {
                ink(r.text_second)
            })
            .when(selected || self.highlights.contains_key(key), |row| {
                let motion = self.highlights.get(key);
                let offset = motion.map_or(0., |h| h.offset) as f32;
                row.child(
                    div()
                        .id("active-fill")
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(offset))
                        .bottom(px(-offset))
                        .rounded(px(radius))
                        .bg(self.card.fill)
                        .shadow(raised(r))
                        .border(px(SelectedRow::border(r)))
                        .border_color(self.card.edge)
                        .pointer_events_none()
                        .opacity(motion.map_or(1., |h| h.opacity) as f32)
                        .children(self.card.stripe()),
                )
            })
            .when(!selected, |row| {
                row.hover(move |row| match bright {
                    Some(bright) => row.bg(hovered).text_color(bright),
                    None => row.bg(hovered),
                })
                .active(move |row| row.bg(pressed))
            })
            .when(into, |row| row.bg(pressed))
            .when(outlined, |row| {
                row.when(!key.starts_with("s:"), |row| row.aria_active_descendant())
                    .child(self.outline(radius, 0.))
            })
    }

    /// A tab's row, `inset` in from the edges the other rows reach: its icon and its ✕ still line up with theirs.
    fn tab(
        &self,
        r: &Row,
        tab_id: &str,
        inset: f32,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let roles = &self.roles;
        // What the row shows of its tab, read without copying the tab.
        let (title, spoken, is_row, is_unloaded, muted, loading, playing, away) = {
            let shell = self.shell.read(cx);
            let b = &shell.store;
            let Some(t) = b.tabs.get(tab_id) else {
                return div().into_any_element();
            };
            let live = b.live.get(tab_id);
            (
                tab_title(t),
                spoken_name(shell, t, None),
                t.is_row(),
                t.is_unloaded(),
                t.muted,
                live.is_some_and(|l| l.is_loading),
                live.is_some_and(|l| l.playing_audio),
                bay_state::store::away_from_pin(t),
            )
        };
        let keyboard = self.has_keyboard(&r.key);
        let selected = self.active.as_deref() == Some(tab_id);
        let multi = !selected && self.selection.iter().any(|s| s == tab_id);
        let renaming = self.renaming.as_deref() == Some(r.key.as_str());
        let faded = self.is_muted(tab_id, selected, cx);
        let icon = self.sized_favicon(tab_id, self.metrics.icon as f32, faded, cx);
        let icon = crate::media::badged(
            icon,
            &self.shell.read(cx).media.state,
            tab_id,
            self.metrics.icon as f32,
            Some(&self.roles),
        );
        let icon = if away {
            let size = self.metrics.icon as f32;
            way_home(icon, size, &self.window_id, tab_id, "row", roles)
        } else {
            icon
        };
        let (close_symbol, close_label) = match (is_row, is_unloaded) {
            (false, _) => (
                "xmark",
                bay_widgets::tokens::hint("Close Tab (⌘W)", "Close Tab (Ctrl+W)"),
            ),
            (true, true) => ("xmark", "Remove Pinned Tab"),
            (true, false) => (
                "minus",
                bay_widgets::tokens::hint("Unload Tab (⌘W)", "Unload Tab (Ctrl+W)"),
            ),
        };
        let (close, mute) = (self.shell.clone(), self.shell.clone());
        let (t_close, t_mute) = (tab_id.to_owned(), tab_id.to_owned());
        let close_button = end_button(format!("close:{tab_id}"), close_symbol, close_label, roles)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                update_store(&close, cx, |b| close_row(b, &t_close));
            });
        let spinner = (loading && !renaming).then(|| Spinner::new(roles.icon).size(LOADING));
        let percent = if self.show_reading_progress {
            self.shell.read(cx).reading_percent(tab_id, false)
        } else {
            0
        };
        let accessible = if percent > 0 {
            format!("{spoken}, {percent}% read")
        } else {
            spoken
        };
        let frame = self
            .row_frame(&r.key, selected)
            .pl(px(LEAD - inset))
            .pr(px(TRAIL - inset))
            .role(Role::Tab)
            .aria_selected(selected)
            .aria_label(SharedString::from(accessible))
            .children(self.driven_ring(tab_id, self.corner(), cx))
            .when(percent > 0 && !renaming, |row| {
                row.child(
                    div()
                        .absolute()
                        .left(px(LEAD - inset + self.metrics.icon as f32 + TITLE_GAP))
                        .right(px(TRAIL - inset + CONTROL))
                        .bottom(px(2.))
                        .pointer_events_none()
                        .child(
                            div()
                                .w(gpui::relative(percent as f32 / 100.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(ink(roles.accent))
                                .opacity(0.7),
                        ),
                )
            })
            .when(multi, |row| {
                row.bg(ink(roles.selected)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(self.corner()))
                        .border(px(1.))
                        .border_color(ink(roles.control_edge))
                        .pointer_events_none(),
                )
            })
            .child(icon)
            .when(playing || muted, |row| {
                row.child(
                    sound_button(format!("mute:{tab_id}"), muted, roles)
                        .when(keyboard, |d| {
                            d.keyboard_stop(Ring::Around(corner::MARK), roles)
                        })
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            update_store(&mute, cx, |b| {
                                let muted = b.tabs.get(&t_mute).is_some_and(|t| t.muted);
                                b.set_site_muted(&t_mute, !muted);
                            });
                        }),
                )
            })
            .child(if renaming {
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(TITLE_GAP))
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                // The slot at the end is empty until the row is hovered, unless something is shown in it.
                let ends = if loading || keyboard { 0. } else { CONTROL };
                roomy_title(&title, "row", 24., ends)
                    .when(faded, |d| d.text_color(ink(roles.text_faint)))
                    .h(px(self.title_height()))
                    .ml(px(TITLE_GAP))
                    .into_any_element()
            })
            .when(!renaming, |row| {
                row.child(hover_slot(spinner, close_button, keyboard))
            });
        self.tab_handlers(frame, tab_id, &title, false)
            .into_any_element()
    }

    fn split(&self, r: &Row, tabs: &[String], cx: &mut Context<BrowserWindow>) -> AnyElement {
        let roles = &self.roles;
        // How far the panes are in from the row, and the line between two of them.
        const INSET: f32 = 3.;
        const LINE: f32 = 16.;
        let selected = self.active.as_ref().is_some_and(|a| tabs.contains(a));
        let radius = corner::nested(self.corner(), INSET);
        let cursor = self
            .is_outlined(&r.key)
            .then(|| {
                bay_runtime::sidebar::split_target(
                    &self.shell.read(cx).store,
                    &self.window_id,
                    r.key.strip_prefix("s:")?,
                    self.keyboard_pane.as_deref(),
                    0,
                )
            })
            .flatten();
        let names: Vec<(String, String, bool, AnyElement)> = tabs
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
                let faded = self.is_muted(t, selected, cx);
                let icon = self.sized_favicon(t, self.metrics.icon as f32, faded, cx);
                (t.clone(), name, faded, icon)
            })
            .collect();
        let title = names
            .iter()
            .map(|(_, n, _, _)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let first = tabs.first().cloned().unwrap_or_default();
        let (shell, w) = (self.shell.clone(), self.window_id.clone());
        let (menu_shell, menu_w) = (self.shell.clone(), self.window_id.clone());
        let menu_tab = first.clone();
        // TabRow.tsx SplitRowItem: each tab a pane of its own (SplitPane) beside a hairline.
        let hovered = ink(roles.hovered);
        let beside = gpui::Rgba {
            a: 0.7,
            ..self.card.text
        };
        let mut row = self
            .row_frame(&r.key, selected)
            .px(px(INSET))
            .role(Role::Tab)
            .aria_selected(selected)
            .aria_label(SharedString::from(format!("Split view, {title}")))
            .aria_description(
                "Left and right choose a pane. Enter opens it. Delete closes just that pane.",
            );
        for (i, (tab, name, faded, icon)) in names.into_iter().enumerate() {
            let pane_active = self.active.as_deref() == Some(tab.as_str());
            let (pane_shell, pane_window, pane_tab) =
                (self.shell.clone(), self.window_id.clone(), tab.clone());
            let pane = div()
                .id(SharedString::from(format!("split-pane:{tab}")))
                .role(Role::Tab)
                .aria_label(pane_label(self.shell.read(cx), &tab, i, tabs.len()))
                .aria_selected(pane_active)
                .when(cursor.as_ref() == Some(&tab), |d| {
                    d.aria_active_descendant().child(self.outline(radius, 0.))
                })
                .when(pane_active, |d| d.child(pane_marker(self.card.text)))
                .relative()
                .map(|row| {
                    super::hover::watch(
                        row,
                        self.view.clone(),
                        super::hover::HoverTarget::Tab(tab.clone()),
                        r.y as f32,
                    )
                })
                .flex_1()
                .min_w_0()
                .h(px(self.metrics.row as f32 - 2. * INSET))
                .rounded(px(radius))
                .children(self.driven_ring(&tab, radius, cx))
                .pl(px(LEAD - INSET))
                .flex()
                .items_center()
                .text_size(px(TextRole::Support.size() + self.look.text.step()))
                .when(selected && !pane_active, |d| d.text_color(beside))
                .when(faded, |d| d.text_color(ink(roles.text_faint)))
                .when(!pane_active, |d| d.hover(move |d| d.bg(hovered)))
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(LINE))
                        .ml(px(TITLE_GAP))
                        .child(crate::site::fade_text_over(name, 24.)),
                )
                .on_mouse_down(MouseButton::Right, {
                    let (shell, window, tab) =
                        (pane_shell.clone(), pane_window.clone(), pane_tab.clone());
                    move |_, _, cx| {
                        cx.stop_propagation();
                        menus::tab_menu(&shell, &window, &tab, cx);
                    }
                })
                .on_mouse_down(MouseButton::Left, {
                    let (shell, tab) = (pane_shell.clone(), pane_tab.clone());
                    move |event, window, cx| press_tab(&shell, &tab, event, window, cx)
                })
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
                                .h(px(LINE))
                                .mr(px(space::HAIR))
                                .flex_none()
                                .bg(ink(roles.separator)),
                        )
                    })
                    .child(pane),
            );
        }
        let row = row
            .on_click(move |_, _, cx| {
                update_store(&shell, cx, |b| b.activate(&first, Some(&w)));
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                menus::tab_menu(&menu_shell, &menu_w, &menu_tab, cx);
            });
        let source = DragSource::Tabs {
            ids: tabs.to_vec(),
            tile: false,
            split: true,
        };
        self.draggable(row, source, &title).into_any_element()
    }

    fn group(
        &self,
        r: &Row,
        group_id: &str,
        collapsed: bool,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let (theme, roles) = (self.theme, &self.roles);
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
        let leading: AnyElement = match (icon, first) {
            (Some(icon), _) => custom_icon(&icon, self.metrics.icon as f32, None, theme),
            (None, Some(first)) => self.favicon(&first, cx),
            _ => div().w(px(self.metrics.icon as f32)).into_any_element(),
        };
        let renaming = self.renaming.as_deref() == Some(r.key.as_str());
        let (close, w) = (self.shell.clone(), self.window_id.clone());
        let g = group_id.to_owned();
        // Dia: the name, then a chevron right after it (∨ open, › closed), no count.
        let name_ink = hex.map_or(roles.text, |hex| {
            roles.readable(bay_theme::design::rgb(hex), &roles.ground)
        });
        let source = DragSource::Group(group_id.to_owned());
        self.header(r, collapsed, &name, leading, ink(name_ink), true, source)
            .when(!renaming, |row| {
                row.child(hover_slot(
                    None,
                    end_button(
                        format!("close-group:{group_id}"),
                        "xmark",
                        "Close Group",
                        roles,
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        update_store(&close, cx, |b| {
                            b.record_sidebar_edit(Some(&w), |b| b.close_group(&g))
                        });
                    }),
                    self.has_keyboard(&r.key),
                ))
            })
            .into_any_element()
    }

    fn folder(
        &self,
        r: &Row,
        folder_id: &str,
        collapsed: bool,
        empty: bool,
        cx: &mut Context<BrowserWindow>,
    ) -> AnyElement {
        let theme = self.theme;
        let name_ink = ink(self.roles.text_second);
        let (name, icon) = {
            let b = &self.shell.read(cx).store;
            match b.pinned_folders.get(folder_id) {
                Some(f) => (f.name.clone(), f.icon.clone()),
                None => return div().into_any_element(),
            }
        };
        // Its own icon, else the app's one folder in the rows' ink (the chevron shows the fold).
        let leading = match icon {
            Some(icon) => custom_icon(&icon, self.metrics.icon as f32, None, theme),
            None => custom_icon(
                "symbol:folder",
                self.metrics.icon as f32,
                Some(ink(self.roles.icon)),
                theme,
            ),
        };
        let name = if name.is_empty() {
            "New Folder".to_owned()
        } else {
            name
        };
        let source = DragSource::Folder(folder_id.to_owned());
        self.header(r, collapsed, &name, leading, name_ink, !empty, source)
            .into_any_element()
    }

    /// A group's or folder's header: its icon and name (or the rename field), a click folds it, a double click renames
    /// it, a right click opens its menu, and it drags.
    #[allow(clippy::too_many_arguments)]
    fn header(
        &self,
        r: &Row,
        collapsed: bool,
        name: &str,
        leading: AnyElement,
        name_ink: gpui::Rgba,
        chevron: bool,
        source: DragSource,
    ) -> Stateful<Div> {
        let renaming = self.renaming.as_deref() == Some(r.key.as_str());
        let (toggle, menu) = (self.shell.clone(), self.shell.clone());
        let (w1, w2) = (self.window_id.clone(), self.window_id.clone());
        let rename_view = self.view.clone();
        let key = r.key.clone();
        let menu_source = source.clone();
        let el = self
            .row_frame(&r.key, false)
            .role(Role::Button)
            .aria_expanded(!collapsed)
            .aria_label(SharedString::from(format!(
                "{name}, {}",
                if collapsed { "collapsed" } else { "expanded" }
            )))
            .child(leading)
            .child(if renaming {
                div()
                    .flex_1()
                    .ml(px(TITLE_GAP))
                    .key_context("RenameField")
                    .child(self.rename_field.clone())
                    .into_any_element()
            } else {
                let open =
                    self.folds
                        .get(&r.key)
                        .copied()
                        .unwrap_or(if collapsed { 0. } else { 1. });
                let chevron_ink = ink(self.roles.icon);
                self.named_chevron(name, TextRole::Label, name_ink, chevron_ink, open, chevron)
                    .into_any_element()
            })
            .on_click(move |event, window, cx| {
                if event.click_count() == 2 {
                    start_rename(&rename_view, &key, window, cx);
                    return;
                }
                update_store(&toggle, cx, |b| {
                    b.record_sidebar_edit(Some(&w1), |b| set_folded(b, &w1, &key, !collapsed))
                });
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                match &menu_source {
                    DragSource::Group(id) => menus::group_menu(&menu, &w2, id, cx),
                    DragSource::Folder(id) => menus::folder_menu(&menu, &w2, id, cx),
                    DragSource::Tabs { .. } => {}
                }
            });
        self.draggable(el, source, name)
    }

    /// Sidebar.tsx NewTabRow: + and "New Tab" in fainter text (brighter on hover), and ⌄ at its end for the open and
    /// recently closed tabs. ⌥ opens the new tab in a split.
    fn new_tab(&self) -> AnyElement {
        const MENU: &str = "Open and recently closed tabs";
        let r = &self.roles;
        let (hover, pressed) = (ink(r.control), ink(r.control_pressed));
        let (shell, w) = (self.shell.clone(), self.window_id.clone());
        let (menu_shell, menu_w) = (self.shell.clone(), self.window_id.clone());
        self.row_frame("new-tab", false)
            .text_color(ink(r.text_faint))
            .role(Role::Button)
            .aria_label("New Tab")
            .child(
                div()
                    .size(px(self.metrics.icon as f32))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new("plus").size(13.).weight(500).color(ink(r.icon))),
            )
            .child(self.label("New Tab"))
            .child(
                // An IconButton but for its chevron, which is the size of the ones that fold.
                div()
                    .id("new-tab-menu")
                    .flex_none()
                    .size(px(IconButtonSize::Small.side()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(corner::SMALL))
                    .hover(move |d| d.bg(hover))
                    .active(move |d| d.bg(pressed))
                    .role(Role::Button)
                    .aria_label(MENU)
                    .tooltip(bay_widgets::tooltip(MENU))
                    .keyboard_stop(Ring::Around(corner::SMALL), r)
                    .child(chevron(1., ink(r.icon)))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        super::overflow::open(&menu_shell, &menu_w, cx);
                    }),
            )
            .on_click(move |event, _, cx| open_new_tab(&shell, &w, event.modifiers().alt, cx))
            .into_any_element()
    }
}

/// New Tab's click: the new tab's panel, or with ⌥ a new pane in a split.
pub(crate) fn open_new_tab(shell: &Entity<Shell>, window_id: &str, split: bool, cx: &mut App) {
    update_store(shell, cx, |b| {
        if split {
            let _ = crate::feature_metrics::split(
                b,
                "sidebar",
                window_id,
                bay_state::store::OpenPane::default(),
            );
        } else {
            b.open_new_tab_panel(window_id, None);
        }
    });
}

/// Folds or opens the group or folder a row's key names (`g:<id>` or `f:<id>`), or the window's space.
pub(super) fn set_folded(b: &mut bay_state::Browser, window_id: &str, key: &str, collapsed: bool) {
    match key.split_once(':') {
        Some(("g", id)) => b.update_group(
            id,
            bay_state::store::GroupPatch {
                collapsed: Some(collapsed),
                ..Default::default()
            },
        ),
        Some(("f", id)) => b.update_pinned_folder(id, None, None, Some(collapsed)),
        None if key == "space-title" => {
            if let Some(space) = b.windows.get(window_id).map(|w| w.space_id.clone()) {
                fold_space(b, &space, collapsed);
            }
        }
        _ => {}
    }
}

/// Folds or opens the space's pinned rows.
fn fold_space(b: &mut bay_state::Browser, space_id: &str, folded: bool) {
    b.update_space(
        space_id,
        bay_state::store::SpacePatch {
            folded: Some(folded),
            ..Default::default()
        },
    );
}

/// What the ✕ at a tab row's end does: the tab closes, and a pinned one that's closed already goes.
pub(super) fn close_row(b: &mut bay_state::Browser, tab_id: &str) {
    if b.tabs
        .get(tab_id)
        .is_some_and(|t| t.is_row() && t.is_unloaded())
    {
        b.remove_tab(tab_id);
    } else {
        b.close_tab(tab_id);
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

/// `title`, out into the `room` after it until `group` is hovered, when the control there shows and the title fades out
/// short of it.
pub(crate) fn roomy_title(title: &str, group: &'static str, fade: f32, room: f32) -> Div {
    let part = |right: f32| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right(px(right))
            .child(crate::site::fade_text_over(title.to_owned(), fade))
    };
    let frame = div().relative().flex_1().min_w_0();
    if room <= 0. {
        return frame.child(part(0.));
    }
    frame
        .child(part(-room).group_hover(group, |d| d.invisible()))
        .child(part(0.).invisible().group_hover(group, |d| d.visible()))
}

/// Mutes or unmutes a tab's site, beside its icon while it plays or is muted.
pub(crate) fn sound_button(id: String, muted: bool, roles: &Roles) -> Stateful<Div> {
    const SIDE: f32 = 18.;
    let name = if muted { "Unmute Site" } else { "Mute Site" };
    let (hover, pressed) = (ink(roles.control), ink(roles.control_pressed));
    own_press(div())
        .id(SharedString::from(id))
        .role(Role::Button)
        .aria_label(name)
        .tooltip(bay_widgets::tooltip(name))
        .ml(px(space::LABEL))
        .size(px(SIDE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(corner::MARK))
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .child(
            Icon::new(if muted {
                "speaker.slash"
            } else {
                "speaker.wave.2"
            })
            .size(12.)
            .color(ink(roles.icon)),
        )
}

/// The speaker in a pinned tab's corner while it plays or is muted.
pub(crate) fn sound_mark(b: &bay_state::Browser, tab: &Tab, roles: &Roles) -> Option<Div> {
    let symbol = if tab.muted {
        "speaker.slash.fill"
    } else if b.live.get(&tab.id).is_some_and(|l| l.playing_audio) {
        "speaker.wave.2.fill"
    } else {
        return None;
    };
    Some(
        div()
            .absolute()
            .bottom(px(3.))
            .right(px(4.))
            .w(px(12.))
            .h(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(symbol).size(8.).color(ink(roles.icon))),
    )
}

/// A pinned tab's unread count, where Settings shows them.
pub(crate) fn unread_of(b: &bay_state::Browser, tab: &Tab) -> Option<Unread> {
    b.settings
        .value("unreadBadges")
        .is_none_or(|v| v.as_bool() != Some(false))
        .then(|| bay_runtime::unread::unread_from_title(&tab.url, &tab.title))
        .flatten()
}

/// A short underline stays legible when a split only has room for icons.
pub(crate) fn pane_marker(color: gpui::Rgba) -> Div {
    div()
        .absolute()
        .left(px(4.))
        .right(px(4.))
        .bottom_0()
        .h(px(2.))
        .rounded_full()
        .bg(color)
        .pointer_events_none()
}

pub(crate) fn pane_label(shell: &Shell, id: &str, index: usize, count: usize) -> String {
    let name = shell
        .store
        .tabs
        .get(id)
        .map(|tab| spoken_name(shell, tab, None))
        .unwrap_or_default();
    format!("Split view, pane {} of {count}, {name}", index + 1)
}

/// What a screen reader calls a tab: its name, its address where another has the same name, then what its row, tile or
/// top tab shows with a picture.
pub(crate) fn spoken_name(shell: &Shell, tab: &Tab, unread: Option<&Unread>) -> String {
    let live = shell.store.live.get(&tab.id);
    let marks = bay_runtime::sidebar::TabMarks {
        unread,
        muted: tab.muted,
        playing: live.is_some_and(|l| l.playing_audio),
        loading: live.is_some_and(|l| l.is_loading),
        asleep: shell.lifecycle.discarded.contains(&tab.id),
    };
    let title = tab_title(tab);
    let site = bay_runtime::sidebar::tab_site(&shell.store, tab);
    let address = (!site.is_empty() && site != title).then_some(site);
    marks.spoken(title, address)
}

/// The button at a row's end.
fn end_button(id: String, symbol: &'static str, name: &'static str, roles: &Roles) -> IconButton {
    IconButton::new(SharedString::from(id), symbol, name, roles).size(IconButtonSize::Small)
}

/// A row's own icon (TabIcon.tsx Icon): a symbol 3 pt under the box in its color (or `tint`), or an emoji.
fn custom_icon(icon: &str, size: f32, tint: Option<gpui::Rgba>, theme: &Theme) -> AnyElement {
    let boxed = div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    if let Some(symbol) = icon.strip_prefix("symbol:") {
        let own = tint
            .is_none()
            .then(|| bay_runtime::symbol_colors::icon_color(Some(icon), theme.dark))
            .flatten();
        let tint = own.map_or_else(|| tint.unwrap_or_else(|| color(&theme.icon)), rgb);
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

/// The sidebar's one chevron, pointing down when `open` is 1.
fn chevron(open: f64, ink: gpui::Rgba) -> Icon {
    Icon::new("chevron.down")
        .rotated(((open - 1.) * std::f64::consts::FRAC_PI_2) as f32)
        .size(9.)
        .weight(600)
        .color(ink)
}

/// HoverSlot.tsx: a control's room at the row's end, showing `rest` until the pointer or the keyboard (`shown`) is on
/// the row and `button` over it then.
fn hover_slot(rest: Option<Spinner>, button: IconButton, shown: bool) -> Div {
    let place = || {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
    };
    div()
        .relative()
        .w(px(CONTROL))
        .h_full()
        .flex_none()
        .children(
            rest.filter(|_| !shown)
                .map(|rest| place().group_hover("row", |d| d.invisible()).child(rest)),
        )
        .child(
            own_press(place())
                .when(!shown, |d| {
                    d.invisible().group_hover("row", |d| d.visible())
                })
                .child(button),
        )
}

/// A left press on a tab, before the click that shows it: its page wakes. Not with a modifier held, which selects or
/// opens a menu, nor on one of the tab's own buttons (`own_press`).
pub(crate) fn press_tab(
    shell: &Entity<Shell>,
    tab_id: &str,
    event: &gpui::MouseDownEvent,
    window: &Window,
    cx: &mut App,
) {
    if event.modifiers.modified() || window.default_prevented() {
        return;
    }
    shell.update(cx, |shell, cx| shell.wake_pressed(tab_id, cx));
}

/// A button in a tab takes the press: the tab under it isn't the one pressed.
pub(crate) fn own_press<E: InteractiveElement>(button: E) -> E {
    button.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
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
        if crate::toolbar_actions::primary_modifier(modifiers) {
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
            let view = b.visible_tab_ids(&w, None);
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

/// A favorite's or pinned tab's unread count, or a dot, in its tile's top corner (UnreadBadge): the left one while the tile is away
/// from its pinned page, whose way back holds the right. The frame's own color cuts it out of the tile.
pub(crate) fn unread_badge(unread: Unread, away: bool, roles: &Roles) -> AnyElement {
    use bay_runtime::unread::unread_label;
    const COUNT: f32 = 16.;
    const DOT: f32 = 9.;
    let (body, label) = match unread {
        Unread::Count(count) => {
            let words = SharedString::from(unread_label(count));
            let label = format!("{words} unread");
            let body = text(TextRole::Badge, roles.on_destructive, words)
                .font_features(even_digits())
                .h(px(COUNT))
                .min_w(px(COUNT))
                .px(px(space::TIGHT))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center();
            (body, label)
        }
        Unread::Dot => (div().size(px(DOT)).rounded_full(), "Unread".to_owned()),
    };
    div()
        .absolute()
        .top(px(space::HAIR))
        .map(|d| {
            if away {
                d.left(px(space::HAIR))
            } else {
                d.right(px(space::HAIR))
            }
        })
        .child(
            body.id("unread")
                .bg(ink(roles.destructive))
                .border(px(1.))
                .border_color(ink(roles.ground[0]))
                .aria_label(SharedString::from(label)),
        )
        .into_any_element()
}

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
    inked_favicon(shell, theme, tab_id, size, custom, false, cx)
}

/// The tab's icon, `gray` when a mod fades it.
fn inked_favicon(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    size: f32,
    custom: bool,
    gray: bool,
    cx: &mut App,
) -> AnyElement {
    let store = &shell.read(cx).store;
    if bay_runtime::tab_icon::show_globe(store, tab_id) {
        return div()
            .id("pending-site-icon")
            .role(Role::Image)
            .aria_label("Loading another site")
            .child(super::tab_icon::fallback("", size, theme))
            .into_any_element();
    }
    let (space, url, favicon, custom, status) = match store.tabs.get(tab_id) {
        Some(t) => (
            t.space_id.clone(),
            t.url.clone(),
            t.favicon.clone(),
            custom.then(|| t.custom_icon.clone()).flatten(),
            super::tab_icon::pull_request(t),
        ),
        None => return div().size(px(size)).into_any_element(),
    };
    let el = if let Some(status) = status {
        super::tab_icon::pull_request_icon(status, size, theme.dark)
    } else {
        let image = page_icon(shell, &space, &url, favicon.as_deref(), theme.dark, cx);
        icon_for(custom.as_deref(), image, &url, size, gray, theme)
    };
    let shell = shell.read(cx);
    let dim = shell.lifecycle.discarded.contains(tab_id);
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

/// A page's icon: the engine's, else a bundled site icon. The app's own pages have none: `tab_icon::fallback` draws
/// their symbols.
pub(crate) fn page_icon(
    shell: &Entity<Shell>,
    space_id: &str,
    url: &str,
    favicon: Option<&str>,
    dark: bool,
    cx: &mut App,
) -> Option<crate::engine::Favicon> {
    if own_page(url).is_some() {
        return None;
    }
    let icon = {
        let s = shell.read(cx);
        let profile = s.store.engine_profile_ref(space_id);
        match s.engine.favicon_cached(profile, url, favicon) {
            Some(found) => found,
            None => {
                let profile = profile.to_owned();
                shell.update(cx, |shell, _| shell.engine.favicon(&profile, url, favicon))
            }
        }
    };
    icon.or_else(|| crate::engine::bundled::site_icon(url, dark))
}

/// A tab's icon: its own (`custom`), its page's, the new tab's mark, or the fallback mark.
fn icon_for(
    custom: Option<&str>,
    image: Option<crate::engine::Favicon>,
    url: &str,
    size: f32,
    gray: bool,
    theme: &Theme,
) -> AnyElement {
    match (custom, image) {
        (Some(custom), _) => custom_icon(custom, size, gray.then(|| color(&theme.icon)), theme),
        (None, Some(image)) => img(image)
            .grayscale(gray)
            .size(px(size))
            .rounded(px(corner::MARK))
            .into_any_element(),
        (None, None) if url.is_empty() => super::tab_icon::new_tab_mark(size, theme.dark),
        (None, None) => super::tab_icon::inked_fallback(url, size, gray, theme),
    }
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
            Some(color(&theme.icon)),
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

/// Hovering a saved page reveals a separate target. The title still resumes the current page.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pin_icon(
    icon: AnyElement,
    size: f32,
    shell: &Entity<Shell>,
    window: &str,
    tab: &str,
    group: &'static str,
    theme: &Theme,
    cx: &App,
) -> AnyElement {
    if !shell
        .read(cx)
        .store
        .tabs
        .get(tab)
        .is_some_and(bay_state::store::away_from_pin)
    {
        return icon;
    }
    way_home(icon, size, window, tab, group, &theme.roles(Ground::Window))
}

/// A saved page's icon with the way back to it over it while `group` is hovered.
fn way_home(
    icon: AnyElement,
    size: f32,
    window: &str,
    tab: &str,
    group: &'static str,
    roles: &Roles,
) -> AnyElement {
    let (id, w) = (tab.to_owned(), window.to_owned());
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(div().group_hover(group, |d| d.invisible()).child(icon))
        .child(
            div()
                .absolute()
                .top(px((size - CONTROL) / 2.))
                .left(px((size - CONTROL) / 2.))
                .invisible()
                .group_hover(group, |d| d.visible())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    end_button(
                        format!("pin-home:{id}"),
                        "arrow.uturn.backward",
                        "Back to Pinned URL",
                        roles,
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        crate::prompts::pin_home(&id, &w, cx);
                    }),
                ),
        )
        .into_any_element()
}
