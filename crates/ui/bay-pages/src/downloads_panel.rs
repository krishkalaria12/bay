//! The quick Downloads panel: the window's downloads as a palette over the page, searched as typed and filtered by kind,
//! ↩ for the selected file and ⌘K for everything else. Its rows and actions are the Library's.

use std::cell::RefCell;
use std::rc::Rc;

use bay_engine_api::calls::PrefsGet;
use bay_host::HostExt;
use bay_runtime::downloads::{
    FILTERS, Filter, Primary, is_finished, primary_of, primary_title, shown_in,
};
use bay_runtime::palette_menu;
use bay_state::model::Download;
use bay_theme::design::{Roles, TextRole, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::tokens::hint;
use bay_widgets::ui::{
    Button, ButtonKind, ListRow, Notice, Select, Surface, ink, style_field, surface_look,
    surface_presence,
};
use bay_widgets::{Icon, ListLayout, virtual_list_shared};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, actions, deferred, div, point,
    prelude::FluentBuilder, px,
};

mod menu;

use bay_parts::downloads::actions::{self as download, Place};
use bay_parts::downloads::download_row;
use bay_parts::page::{Host, page_behind, page_theme};

const WIDTH: f32 = 760.;
/// The panel's height, in the window's room: what its rows take, with space for a word where there are none.
const HEIGHT: std::ops::RangeInclusive<f32> = 208. ..=560.;
/// Its height with nothing downloaded yet.
const EMPTY: f32 = 288.;
const HEAD: f32 = 52.;
const FOOT: f32 = 44.;
/// How far it rises as it opens.
const RISE: f32 = 6.;
const ASK_PREF: &str = "download.prompt_for_download";

actions!(
    downloads_panel,
    [
        Dismiss,
        Submit,
        Reveal,
        Next,
        Previous,
        Actions,
        Filters,
        CopyLink,
        RemoveSelected
    ]
);

pub fn bind_keys(cx: &mut App) {
    menu::bind_keys(cx);
    cx.bind_keys(key_bindings(cfg!(target_os = "macos")));
}

fn key_bindings(macos: bool) -> Vec<KeyBinding> {
    let context = Some("DownloadsPanel");
    let mut keys = vec![
        KeyBinding::new("escape", Dismiss, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("down", Next, context),
        KeyBinding::new("tab", Next, context),
        KeyBinding::new("ctrl-n", Next, context),
        KeyBinding::new("up", Previous, context),
        KeyBinding::new("shift-tab", Previous, context),
        KeyBinding::new("shift-backspace", RemoveSelected, context),
    ];
    if macos {
        keys.extend([
            KeyBinding::new("ctrl-p", Previous, context),
            KeyBinding::new("cmd-enter", Reveal, context),
            KeyBinding::new("cmd-k", Actions, context),
            KeyBinding::new("cmd-p", Filters, context),
            KeyBinding::new("shift-cmd-c", CopyLink, context),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-enter", Reveal, context),
            KeyBinding::new("ctrl-k", Actions, context),
            KeyBinding::new("ctrl-p", Filters, context),
            KeyBinding::new("shift-ctrl-c", CopyLink, context),
        ]);
    }
    keys
}

/// How tall the panel is for `count` downloads in a window `window` tall.
fn panel_height(count: usize, window: f32) -> f32 {
    let wanted = match count {
        0 => EMPTY,
        n => HEAD + n as f32 * ListRow::TALL + 2. * space::LABEL + FOOT,
    };
    let most = (window - 2. * space::WIDE).min(*HEIGHT.end());
    wanted.min(most).max(*HEIGHT.start())
}

/// Filtered rows cached across frames for `(store_rev, query, filter)`.
struct CachedRows {
    rev: u64,
    query: String,
    filter: Filter,
    total_count: usize,
    rows: Rc<Vec<Download>>,
    layout: Rc<ListLayout>,
}

pub struct DownloadsPanel {
    host: Host,
    window_id: String,
    field: Entity<TextInput>,
    focus: FocusHandle,
    filter: Filter,
    selected: usize,
    /// Whether the panel showed last time the store changed, to start over when it opens.
    shown: bool,
    revealed: Option<String>,
    /// The most downloads there were since it opened. It keeps their room, so it doesn't shrink under the pointer.
    most: usize,
    /// "Ask Where to Save Each File", once the engine has said.
    ask_where: Option<bool>,
    scroll: ScrollHandle,
    /// ⌘K's or ⌘P's menu, drawn in the panel.
    menu: Option<menu::PaletteMenu>,
    /// How many times it has opened: each opening has its own glass.
    opened: usize,
    cached_rows: RefCell<Option<CachedRows>>,
}

impl DownloadsPanel {
    pub fn new(host: Host, window_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextInput::new("Search downloads", cx));
        cx.subscribe_in(&field, window, |this, _, _: &TextChanged, _, cx| {
            this.selected = 0;
            this.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        })
        .detach();
        host.observe_in(window, cx, |this, window, cx| this.follow(window, cx))
            .detach();
        Self {
            host,
            window_id,
            field,
            focus: cx.focus_handle(),
            filter: Filter::All,
            selected: 0,
            shown: false,
            revealed: None,
            most: 0,
            opened: 0,
            ask_where: None,
            scroll: ScrollHandle::new(),
            menu: None,
            cached_rows: RefCell::new(None),
        }
    }

    fn scroll_to_selected(&self) {
        let top = space::LABEL + self.selected as f32 * ListRow::TALL;
        let bottom = top + ListRow::TALL + space::LABEL;
        let viewport = f32::from(self.scroll.bounds().size.height);
        if viewport <= 0. {
            self.scroll
                .set_offset(point(px(0.), px(-(top - space::LABEL).max(0.))));
            return;
        }
        let current = -f32::from(self.scroll.offset().y);
        let next = if top < current {
            (top - space::LABEL).max(0.)
        } else if bottom > current + viewport {
            (bottom - viewport).max(0.)
        } else {
            return;
        };
        self.scroll.set_offset(point(px(0.), px(-next)));
    }

    fn is_open(&self, cx: &App) -> bool {
        self.host
            .store(cx)
            .window_ui
            .get(&self.window_id)
            .is_some_and(|ui| ui.downloads_open)
    }

    /// Opened: it starts over, with the keyboard in the field, and asks the engine for the save setting.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.is_open(cx);
        let was_shown = self.shown;
        let destination = self
            .host
            .store(cx)
            .window_ui
            .get(&self.window_id)
            .and_then(|ui| ui.download_focus.clone());
        if open && (!was_shown || destination.is_some() && destination != self.revealed) {
            self.revealed.clone_from(&destination);
            self.opened += 1;
            self.most = 0;
            self.menu = None;
            self.filter = Filter::All;
            self.selected = 0;
            self.field.update(cx, |f, cx| f.set_text("", cx));
            if let Some(id) = destination
                && let Some(index) = self.cached(cx).1.iter().position(|d| d.id == id)
            {
                self.selected = index;
            }
            self.scroll_to_selected();
            window.focus(&self.field.focus_handle(cx), cx);
            self.read_ask_where(cx);
        }
        self.shown = open;
        if open || was_shown {
            cx.notify();
        }
    }

    fn profile(&self, cx: &App) -> String {
        let b = self.host.store(cx);
        b.windows
            .get(&self.window_id)
            .map(|w| b.engine_profile(&w.space_id))
            .unwrap_or_default()
    }

    fn read_ask_where(&mut self, cx: &mut Context<Self>) {
        let profile = self.profile(cx);
        let name = ASK_PREF.to_owned();
        let (tx, rx) = futures::channel::oneshot::channel();
        self.host
            .ask_engine(&profile, PrefsGet { name }, cx, move |answer| {
                let _ = tx.send(answer.ok().and_then(|pref| pref.value.as_bool()));
            });
        cx.spawn(async move |this, cx| {
            if let Ok(ask) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.ask_where = ask;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn cached(&self, cx: &App) -> (usize, Rc<Vec<Download>>, Rc<ListLayout>) {
        let rev = self.host.store_revision(cx);
        let query = self.field.read(cx).text();
        let mut slot = self.cached_rows.borrow_mut();
        if let Some(cached) = slot.as_ref()
            && cached.rev == rev
            && cached.filter == self.filter
            && cached.query == query
        {
            return (
                cached.total_count,
                Rc::clone(&cached.rows),
                Rc::clone(&cached.layout),
            );
        }
        let b = self.host.store(cx);
        let all = b.downloads_in(&self.window_id);
        let total_count = all.len();
        let rows: Vec<Download> = shown_in(&all, query, self.filter)
            .into_iter()
            .cloned()
            .collect();
        let layout = Rc::new(ListLayout::from_heights(
            std::iter::once(space::LABEL)
                .chain(std::iter::repeat_n(ListRow::TALL, rows.len()))
                .chain(std::iter::once(space::LABEL)),
        ));
        let rows = Rc::new(rows);
        let entry = slot.insert(CachedRows {
            rev,
            query: query.to_owned(),
            filter: self.filter,
            total_count,
            rows,
            layout,
        });
        (
            entry.total_count,
            Rc::clone(&entry.rows),
            Rc::clone(&entry.layout),
        )
    }

    fn current(&self, cx: &App) -> Option<Download> {
        let (_, rows, _) = self.cached(cx);
        let at = self.selected.min(rows.len().saturating_sub(1));
        rows.get(at).cloned()
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        if !self.field.read(cx).text().is_empty() {
            self.field.update(cx, |f, cx| f.set_text("", cx));
            self.selected = 0;
            return cx.notify();
        }
        self.close(cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let w = self.window_id.clone();
        self.host.edit(cx, |b| b.set_downloads_open(&w, false));
    }

    /// Runs an action on the selected download that has no menu to say how it went.
    fn run(&mut self, d: &Download, choice: &str, cx: &mut Context<Self>) {
        download::run_in_list(&self.host, &self.window_id, d, choice, cx);
    }

    fn open_folder(&mut self, cx: &mut Context<Self>) {
        let failed = download::toast_failure(&self.host, &self.window_id);
        download::open_folder(cx, failed);
    }

    fn show_all(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        download::show_all(&self.host, &self.window_id, cx);
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.current(cx) else {
            return self.open_folder(cx);
        };
        let choice = match primary_of(Some(&d), download::file_exists(&d)) {
            Primary::Folder => return self.open_folder(cx),
            Primary::Open => "open",
            Primary::Pause => "pause",
            Primary::Resume => "resume",
            Primary::Remove => "remove",
        };
        self.run(&d, choice, cx);
    }

    fn reveal(&mut self, _: &Reveal, _: &mut Window, cx: &mut Context<Self>) {
        match self.current(cx).filter(is_finished) {
            Some(d) => self.run(&d, "reveal", cx),
            None => self.open_folder(cx),
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.cached(cx).1.len();
        if count == 0 {
            return;
        }
        let at = self.selected.min(count - 1) as isize;
        self.selected = (at + delta).rem_euclid(count as isize) as usize;
        self.scroll_to_selected();
        cx.notify();
    }

    fn copy_link(&mut self, _: &CopyLink, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.current(cx) {
            self.run(&d, "copy", cx);
        }
    }

    fn remove_selected(&mut self, _: &RemoveSelected, _: &mut Window, cx: &mut Context<Self>) {
        if !self.field.read(cx).text().is_empty() {
            return;
        }
        if let Some(d) = self.current(cx).filter(|d| d.state != "downloading") {
            self.run(&d, "remove", cx);
        }
    }

    /// ⌘P: the kinds of file to show.
    fn filters(&mut self, _: &Filters, window: &mut Window, cx: &mut Context<Self>) {
        let actions = palette_menu::filter_actions(self.filter);
        self.open_menu(menu::MenuFor::Filter, "Show".into(), actions, window, cx);
    }

    /// ⌘K: what can be done with the selected download, then the panel's own.
    fn actions(&mut self, _: &Actions, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_some_and(|menu| !menu.closing) {
            return self.close_menu(window, cx);
        }
        let d = self.current(cx);
        let clearable = self
            .host
            .store(cx)
            .downloads_in(&self.window_id)
            .iter()
            .any(|x| x.state != "downloading");
        let mut actions = d
            .as_ref()
            .map(|d| download::offered(&self.host, d, cx))
            .unwrap_or_default();
        actions.extend(palette_menu::panel_actions(
            d.is_none(),
            self.ask_where,
            clearable,
        ));
        for action in &mut actions {
            action.hint = action.hint.take().map(menu::system_hint);
        }
        let title = d
            .as_ref()
            .map(|d| d.filename.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Downloads".into());
        let on = menu::MenuFor::Actions(d.map(|d| d.id));
        self.open_menu(on, title, actions, window, cx);
    }
}

impl Focusable for DownloadsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DownloadsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.is_open(cx);
        let role = SurfaceRole::Palette;
        let key = SharedString::from(format!("downloads-shown:{}", self.window_id));
        let Some(shown) = surface_presence(key, role, open, window, cx) else {
            self.menu = None;
            return div().into_any_element();
        };
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        let look = surface_look(role, &theme, window);
        let r = look.roles;
        style_field(&self.field, &r, cx);

        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = (vw - 2. * space::BLOCK).min(WIDTH);
        let (count, rows, layout) = self.cached(cx);
        self.most = self.most.max(count);
        // Once the last one's gone, there's room for the words that say so.
        let height = panel_height(self.most, vh).max(panel_height(count, vh));
        let top = ((vh - height) / 2.).max(space::BLOCK) + RISE * (1. - shown);

        let selected = self.selected.min(rows.len().saturating_sub(1));
        let current = rows.get(selected);
        let primary = primary_of(
            current,
            current.is_some_and(|d| download::shown_there(d, cx)),
        );
        let content = div()
            .h(px(height))
            .flex()
            .flex_col()
            .child(self.head(&r, cx))
            .child(match rows.is_empty() {
                true => self.nothing(&r, count > 0, cx),
                false => self.list(&r, rows, layout, selected, cx),
            })
            .child(foot(&r, primary, cx));
        let id = SharedString::from(format!("downloads-surface:{}", self.opened));
        let mut surface = Surface::new(id, &look).shown(shown).child(content);
        if let Some(behind) = page_behind(self.host.store(cx), &self.window_id, &theme) {
            surface = surface.behind(behind);
        }
        // A menu may be taller than a short panel: it goes on over the page, up to the window's edge.
        let room = (vh + height) / 2. - space::BLOCK;
        let menu = self.render_menu(&theme, (width, room), window, cx);

        let panel = div()
            .id("downloads-panel")
            .absolute()
            .inset_0()
            .when(!open, |d| d.pointer_events_none())
            .when(open, |d| {
                d.key_context("DownloadsPanel")
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::dismiss))
                    .on_action(cx.listener(Self::submit))
                    .on_action(cx.listener(Self::reveal))
                    .on_action(cx.listener(|this, _: &Next, _, cx| this.step(1, cx)))
                    .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(-1, cx)))
                    .on_action(cx.listener(Self::actions))
                    .on_action(cx.listener(Self::filters))
                    .on_action(cx.listener(Self::copy_link))
                    .on_action(cx.listener(Self::remove_selected))
                    .occlude()
                    .role(gpui::Role::Dialog)
                    .aria_label("Downloads")
                    .child(
                        div()
                            .id("downloads-away")
                            .absolute()
                            .inset_0()
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    )
            })
            .child(
                div()
                    .id("downloads-palette")
                    .absolute()
                    .left(px((vw - width) / 2.))
                    .top(px(top))
                    .w(px(width))
                    .h(px(height))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(surface)
                    .children(menu),
            );
        deferred(panel).with_priority(1).into_any_element()
    }
}

impl DownloadsPanel {
    /// The search field, and which kinds of file show.
    fn head(&self, r: &Roles, cx: &mut Context<Self>) -> AnyElement {
        let filter = FILTERS
            .iter()
            .find(|(f, ..)| *f == self.filter)
            .map_or(FILTERS[0].1, |(_, title, _)| title);
        div()
            .flex_none()
            .h(px(HEAD))
            .px(px(space::ROW))
            .flex()
            .items_center()
            .gap(px(space::ITEM))
            .border_b(px(1.))
            .border_color(ink(r.separator))
            .child(
                Icon::new("magnifyingglass")
                    .size(TextRole::PanelTitle.size())
                    .color(ink(r.icon)),
            )
            .child(div().flex_1().min_w_0().child(self.field.clone()))
            .child(
                Select::new("downloads-filter", "Kind of file", filter, r)
                    .choices(FILTERS.map(|(_, title, _)| title.into()))
                    .about(Some(hint("⌘P", "Ctrl+P").into()))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.filters(&Filters, window, cx)),
                    ),
            )
            .into_any_element()
    }

    fn nothing(&self, r: &Roles, any: bool, cx: &mut Context<Self>) -> AnyElement {
        let notice = if any {
            Notice::no_matches(r)
        } else {
            Notice::empty("arrow.down.circle", "No downloads yet", r)
                .detail("Files you download appear here.")
                .action(
                    Button::new("downloads-empty-open", "Open Downloads Folder", r)
                        .on_click(cx.listener(|this, _, _, cx| this.open_folder(cx))),
                )
        };
        div().flex_1().min_h_0().child(notice).into_any_element()
    }

    fn list(
        &self,
        r: &Roles,
        rows: Rc<Vec<Download>>,
        layout: Rc<ListLayout>,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (host, window_id, r, this) = (
            self.host.clone(),
            self.window_id.clone(),
            *r,
            cx.entity().downgrade(),
        );
        div()
            .id("downloads-listbox")
            .role(gpui::Role::ListBox)
            .aria_label("Downloads")
            .flex_1()
            .min_h_0()
            .child(virtual_list_shared(
                "downloads-rows",
                layout,
                &self.scroll,
                move |range, _, cx| {
                    range
                        .map(|item| {
                            let Some(index) = item.checked_sub(1) else {
                                return div().into_any_element();
                            };
                            let Some(d) = rows.get(index) else {
                                return div().into_any_element();
                            };
                            let picked = index == selected;
                            let row = download_row(&host, &window_id, d, &r, Place::Panel, cx)
                                .role(gpui::Role::ListBoxOption)
                                .selected(picked)
                                .keep_controls(picked)
                                .current(false);
                            let view = this.clone();
                            div()
                                .id(SharedString::from(format!("downloads-row-{}", d.id)))
                                .px(px(space::LABEL))
                                .h(px(ListRow::TALL))
                                .flex_none()
                                .on_hover(move |hovered: &bool, _, cx| {
                                    if *hovered {
                                        let _ = view.update(cx, |this, cx| {
                                            if this.selected != index {
                                                this.selected = index;
                                                cx.notify();
                                            }
                                        });
                                    }
                                })
                                .child(row)
                                .into_any_element()
                        })
                        .collect()
                },
            ))
            .into_any_element()
    }
}

/// What ↩ and ⌘K do.
fn foot(r: &Roles, primary: Primary, cx: &mut Context<DownloadsPanel>) -> impl IntoElement {
    div()
        .flex_none()
        .h(px(FOOT))
        .px(px(space::LABEL))
        .flex()
        .items_center()
        .justify_between()
        .border_t(px(1.))
        .border_color(ink(r.separator))
        .child(
            Button::new("downloads-all", "Show All Downloads", r)
                .kind(ButtonKind::Plain)
                .on_click(cx.listener(|this, _, _, cx| this.show_all(cx))),
        )
        .child(
            div()
                .flex()
                .gap(px(space::TIGHT))
                .child(
                    Button::new("downloads-primary", primary_title(primary), r)
                        .kind(ButtonKind::Plain)
                        .keys("↩")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.submit(&Submit, window, cx)),
                        ),
                )
                .child(
                    Button::new("downloads-actions", "Actions", r)
                        .kind(ButtonKind::Plain)
                        .keys(hint("⌘K", "Ctrl+K"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.actions(&Actions, window, cx)),
                        ),
                ),
        )
}
