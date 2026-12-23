//! A browser window: the backdrop, the sidebar, the page card, and the command
//! bar over it. It draws from the shell's store and changes it through `app::update_store`.

use std::{collections::HashSet, rc::Rc};

use bay_theme::{LookInputs, Theme, theme_for_rc, theme_key};
use bay_widgets::WindowBackdrop;
use bay_widgets::color;
use bay_widgets::text_input::{TextChanged, TextInput};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, MouseButton, Pixels, Point, Window,
    WindowAppearance, WindowBackgroundAppearance, actions, div, prelude::*, px,
};

use crate::app::{Shell, update_store};
use crate::card::{self, CardLayout};
use crate::command_bar::CommandBar;
use crate::sidebar;

mod drag_input;
mod outline;

#[path = "tab_switcher.rs"]
mod switcher;
pub(crate) use switcher::app_resigned;
pub(crate) use switcher::{start_switcher_capture, switcher_input};

actions!(
    bay_window,
    [
        CloseFind,
        FindNext,
        FindPrevious,
        CommitRename,
        CancelRename
    ]
);

pub use bay_widgets::layout;

pub fn bind_keys(cx: &mut App) {
    crate::command_bar::bind_keys(cx);
    card::bind_keys(cx);
    sidebar::bind_keys(cx);
    crate::space_panel::bind_keys(cx);
    crate::pages::bookmark_dialog::bind_keys(cx);
    crate::settings::bind_keys(cx);
    crate::pages::downloads_panel::bind_keys(cx);
    cx.bind_keys([
        gpui::KeyBinding::new("enter", CommitRename, Some("RenameField")),
        gpui::KeyBinding::new("escape", CancelRename, Some("RenameField")),
    ]);
}

/// The two places that keep the hidden window buttons shown.
#[derive(Clone, Copy)]
enum CaptionArea {
    Edge,
    Buttons,
}

pub struct BrowserWindow {
    pub shell: Entity<Shell>,
    pub host: std::rc::Rc<crate::host::ShellHost>,
    pub id: String,
    pub command_bar: Entity<CommandBar>,
    /// The downloads palette, shown while the window's downloads are open.
    downloads_panel: Entity<crate::pages::downloads_panel::DownloadsPanel>,
    focus: FocusHandle,
    /// The tab whose page last had the keyboard.
    focused_tab: Option<String>,
    /// Whether the window's background is see-through now (a glass theme's material needs it).
    see_through: bool,
    /// New Space, or a space's name and look, at the sidebar's foot.
    pub space_panel: Option<Entity<crate::space_panel::SpacePanel>>,
    pub live_icon: Option<Entity<crate::icon_grid::IconGrid>>,
    /// A bookmark sheet or ⌘D's panel, when the shell asks this window for one.
    bookmark_dialog: Option<Entity<crate::pages::bookmark_dialog::BookmarkDialogView>>,
    /// The app's own pages its tabs show (bay://history…).
    pub pages: crate::pages::Pages,
    /// The store revision `pages` were made for.
    pages_at: Option<u64>,
    /// The ⌃⇥ switcher (sidebar/TabSwitcher.tsx): the recent tabs, the one chosen, and whether it shows yet.
    switcher: Option<(Vec<String>, usize, bool)>,
    switcher_generation: u64,
    switcher_focus: Option<FocusHandle>,
    /// The tabs a drag from this window's sidebar holds, for a release outside the window.
    drag_out: Option<Vec<String>>,
    /// Escape cancels a drag before any key binding (a focused row's or field's) can take the key.
    _drag_escape: gpui::Subscription,
    /// The hidden sidebar shown over the page (App.tsx SidebarPeek), and the hide that waits for the pointer.
    peek_out: bool,
    peek_target: bool,
    pointer_in_peek: bool,
    peek_hide: Option<gpui::Task<()>>,
    /// Where the pointer is while the window controls bar is hidden: the top edge, or the buttons it shows.
    caption_pointer: [bool; 2],
    caption_hover: bool,
    caption_hide: Option<gpui::Task<()>>,
    /// Horizontal scroll gathered toward a swipe between spaces, and when the last one switched.
    swipe: bay_runtime::space_switcher::Wheel,
    /// The sidebar's scroll, drag, keyboard and rename state.
    pub sidebar: sidebar::SidebarState,
    pub sidebar_focus: FocusHandle,
    pub rename_field: Entity<TextInput>,
    /// Find on the shown tab: its field, and the request it was last focused for.
    pub find_field: Entity<TextInput>,
    pub replace_field: Entity<TextInput>,
    outline: Option<outline::Outline>,
    find_request: Option<(String, u64)>,
    /// What the last replace said ("3 replaced", "No matches"), and whether it's an error.
    pub find_note: Option<(String, bool)>,
    find_note_version: u64,
    pub(crate) card_size: (f64, f64),
    pub(crate) split_drop: Option<card::split_drop::Preview>,
    /// Where a divider drag started.
    pub divider_origin: Option<Point<Pixels>>,
    /// Each pane's bookmarks bar: the first bookmark that doesn't fit, while one doesn't.
    pub bookmarks_fit: std::collections::HashMap<String, usize>,
    /// The pager's and the download flight's motion.
    pub motion: crate::motion::WindowMotion,
    /// The tabs the window showed when it opened: a blank one waits instead of opening the command bar.
    launch_tabs: HashSet<String>,
    bar_was_open: bool,
    layout_timing: bay_widgets::frames::LayoutTiming,
    frame_pending: Rc<std::cell::Cell<Option<u64>>>,
    last_placeholder: Option<gpui::Rgba>,
    /// The only bands outside the page area a masked report may show.
    pub(crate) report_bands: (f32, f32, bool),
}

impl BrowserWindow {
    /// Escape during a drag: the strip's or the sidebar's lands back where it started, and an outgoing payload is
    /// dropped so letting go outside the window opens nothing. False when no drag was running.
    fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cancelled = crate::tab_strip::drag::cancel(self, window, cx)
            || sidebar::drag_motion::cancel(self, window, cx)
            || self.drag_out.is_some();
        sidebar::dev::record(|| {
            serde_json::json!({
                "kind": "dragEscape", "window": self.id, "cancelled": cancelled,
                "armed": self.drag_out.is_some(),
            })
        });
        if cancelled {
            self.split_drop = None;
            cx.stop_active_drag(window);
            cx.notify();
            self.drag_out = None;
        }
        cancelled
    }

    pub fn dev_overlay_state(&self, cx: &App) -> serde_json::Value {
        serde_json::json!({
            "palette": self.command_bar.read(cx).dev_state(cx),
            "switcher": self.switcher.as_ref().map(|(ids, index, visible)| serde_json::json!({
                "ids": ids, "index": index, "visible": visible,
            })),
            "hover": self.sidebar.hover.as_ref().map(|h| format!("{:?}", h.target)),
            "findText": self.find_field.read(cx).text(),
            "replacement": self.replace_field.read(cx).text(),
        })
    }

    pub fn new(
        shell: Entity<Shell>,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let small = shell
            .read(cx)
            .store
            .windows
            .get(&id)
            .is_some_and(|w| w.is_small());
        let layout_timing =
            crate::diagnostics::observe_frames(window, cx, Some((id.clone(), small)));
        let frame_pending = Rc::new(std::cell::Cell::new(None));
        let submitted = frame_pending.clone();
        window
            .on_frame_presented(move |_, _, _| submitted.set(None))
            .detach();
        cx.on_release(|view, _| {
            crate::platform::caption::forget(&view.id);
            if view.switcher.is_some() {
                switcher::capture(false);
            }
        })
        .detach();
        // A plugin can replace the entire layout from a button action. If
        // that button disappears, Tab still needs a live ancestor to start from.
        cx.on_focus_lost(window, |this, window, cx| {
            if crate::plugins::ui::owns_window(&this.id)
                && let Some(target) = window.focus_lost_restore_target(cx)
            {
                window.focus(&target, cx);
            }
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.dismiss_hover(cx);
                this.hint_modifiers(gpui::Modifiers::default(), cx);
                this.cancel_swipe(cx);
            }
        })
        .detach();
        cx.observe_in(&shell, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        // The system turning dark or light changes what Adaptive Dark Mode darkens, and the menus' state.
        let mut last_appearance = window.appearance();
        cx.observe_window_appearance(window, move |this, window, cx| {
            let now = window.appearance();
            if now != last_appearance {
                last_appearance = now;
                this.shell.update(cx, |shell, cx| shell.changed(cx));
            }
        })
        .detach();
        let find_field = cx.new(|cx| TextInput::new("Find on Page", cx));
        let replace_field = cx.new(|cx| TextInput::new("Replace", cx));
        cx.subscribe_in(
            &find_field,
            window,
            |this, field, _: &TextChanged, _, cx| {
                let query = field.read(cx).text().to_owned();
                this.find_changed(query, cx);
            },
        )
        .detach();
        let launch_tabs = shell
            .read(cx)
            .store
            .active_tab_id(&id, None)
            .into_iter()
            .collect();
        let host = std::rc::Rc::new(crate::host::ShellHost(shell.clone()));
        let command_bar = cx.new(|cx| CommandBar::new(host.clone(), id.clone(), window, cx));
        let downloads_panel = cx.new(|cx| {
            crate::pages::downloads_panel::DownloadsPanel::new(host.clone(), id.clone(), window, cx)
        });
        let view = cx.entity().downgrade();
        let handle = window.window_handle();
        let drag_escape = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key != "escape" || window.window_handle() != handle {
                return;
            }
            if view
                .update(cx, |this, cx| this.cancel_drag(window, cx))
                .unwrap_or(false)
            {
                cx.stop_propagation();
            }
        });
        Self {
            host,
            shell,
            id,
            command_bar,
            downloads_panel,
            focus: cx.focus_handle(),
            focused_tab: None,
            see_through: false,
            space_panel: None,
            live_icon: None,
            bookmark_dialog: None,
            bookmarks_fit: Default::default(),
            pages: crate::pages::Pages::default(),
            pages_at: None,
            swipe: Default::default(),
            switcher: None,
            switcher_generation: 0,
            switcher_focus: None,
            drag_out: None,
            _drag_escape: drag_escape,
            peek_out: false,
            peek_target: false,
            pointer_in_peek: false,
            peek_hide: None,
            caption_pointer: [false; 2],
            caption_hover: false,
            caption_hide: None,
            sidebar: sidebar::SidebarState::default(),
            sidebar_focus: cx.focus_handle().tab_stop(true),
            rename_field: cx.new(|cx| TextInput::new("Name", cx)),
            find_field,
            replace_field,
            outline: None,
            find_request: None,
            find_note: None,
            find_note_version: 0,
            card_size: (0., 0.),
            split_drop: None,
            divider_origin: None,
            motion: Default::default(),
            launch_tabs,
            bar_was_open: false,
            layout_timing,
            frame_pending,
            last_placeholder: None,
            report_bands: (0., 0., false),
        }
    }

    /// The keyboard follows the store: an opened command bar or Find takes it, and a tab switched to gives it to its
    /// page (as in Chrome, so Space reaches the page rather than the row that was clicked). A blank tab switched to opens
    /// the command bar (BlankTabSurface), unless the window opened showing it.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell.update(cx, |shell, _| {
            shell
                .overview_request
                .take_if(|id| *id == self.id)
                .is_some()
        }) {
            self.show_overview(window, cx);
        }
        self.refresh_hints(cx);
        crate::ask::follow(self, window, cx);
        // What a menu or command asked of this window's sidebar: a rename, or the keyboard.
        let (rename, focus) = self.shell.update(cx, |shell, _| {
            let rename = shell
                .rename_request
                .take_if(|(w, _)| *w == self.id)
                .map(|(_, key)| key);
            let focus = shell
                .focus_sidebar_request
                .take_if(|w| *w == self.id)
                .is_some();
            (rename, focus)
        });
        if focus {
            self.focus_sidebar(window, cx);
        }
        let switch = self.shell.update(cx, |shell, _| {
            shell
                .switcher_request
                .take_if(|(w, _)| *w == self.id)
                .map(|(_, back)| back)
        });
        if let Some(backward) = switch {
            if self.switcher.is_none() {
                self.switcher_focus = window.focused(cx);
            }
            self.step_switcher(backward, cx);
            if self.switcher.is_some() {
                window.focus(&self.focus, cx);
            }
        }
        // The space panel this window shows, if any.
        let wanted = self
            .shell
            .read(cx)
            .edit_space
            .clone()
            .filter(|(w, _, _)| *w == self.id);
        match wanted {
            Some((_, space, at_look)) if self.space_panel.is_none() => {
                let w = self.id.clone();
                let space = (!space.is_empty()).then_some(space);
                self.space_panel = Some(cx.new(|cx| {
                    crate::space_panel::SpacePanel::new(
                        self.host.clone(),
                        w,
                        space,
                        at_look,
                        window,
                        cx,
                    )
                }));
            }
            None if self.space_panel.is_some() => {
                self.space_panel = None;
                window.focus(&self.focus_handle_for_page(cx), cx);
            }
            _ => {}
        }
        // The bookmark dialog this window shows, if any: a new request replaces the one shown.
        let wanted = self
            .shell
            .read(cx)
            .bookmark_dialog
            .clone()
            .filter(|r| r.window_id == self.id);
        let shown = self
            .bookmark_dialog
            .as_ref()
            .map(|d| d.read(cx).request().clone());
        if wanted != shown {
            let had = self.bookmark_dialog.take().is_some();
            match wanted {
                Some(request) => {
                    self.bookmark_dialog = Some(cx.new(|cx| {
                        crate::pages::bookmark_dialog::BookmarkDialogView::new(
                            self.host.clone(),
                            request,
                            window,
                            cx,
                        )
                    }));
                }
                None if had => window.focus(&self.focus_handle_for_page(cx), cx),
                None => {}
            }
        }
        if self.bookmark_dialog.is_some() || self.live_icon.is_some() {
            return;
        }
        if let Some(key) = rename {
            return self.begin_rename(&key, window, cx);
        }
        if self.sidebar.renaming.is_some() || self.sidebar.keyboard_row.is_some() {
            return;
        }
        let shell = self.shell.read(cx);
        let b = &shell.store;
        let panel_open = b.window_ui.get(&self.id).is_some_and(|ui| ui.panel.open);
        let active = b.active_tab_id(&self.id, None);
        let page = active
            .as_ref()
            .and_then(|id| shell.live(id))
            .map(|live| live.native.clone());
        let blank = active
            .as_ref()
            .and_then(|id| b.tabs.get(id))
            .is_some_and(|t| t.url.is_empty());
        let find = active
            .as_ref()
            .and_then(|id| b.find.get(id).map(|f| (id.clone(), f.clone())));
        if panel_open {
            self.bar_was_open = true;
            return;
        }
        // Find asked for (⌘F): its field takes the keyboard with the query selected.
        if let Some((tab, f)) = find.filter(|(_, f)| f.open)
            && let Some(request) = f.focus_request
            && self.find_request.as_ref() != Some(&(tab.clone(), request))
        {
            let query = f.query.clone();
            // Opened with a query (⌘E, ⌘G with nothing found yet): the page looks for it at once.
            if !query.is_empty()
                && let Some(live) = shell.live(&tab)
            {
                live.page().find(&query, true, false);
            }
            self.find_request = Some((tab.clone(), request));
            self.load_outline(&tab, cx);
            self.find_field
                .update(cx, |field, cx| field.set_text(query, cx));
            window.focus(&self.find_field.focus_handle(cx), cx);
            return;
        }
        let bar_was_open = std::mem::take(&mut self.bar_was_open);
        if bar_was_open || self.focused_tab != active {
            let switched = self.focused_tab != active;
            self.focused_tab.clone_from(&active);
            if switched
                && blank
                && let Some(tab) = active.as_ref().filter(|id| !self.launch_tabs.contains(*id))
            {
                let (w, t) = (self.id.clone(), tab.clone());
                let shell = self.shell.clone();
                cx.defer(move |cx| {
                    update_store(&shell, cx, |b| {
                        if b.active_tab_id(&w, None).as_deref() == Some(t.as_str())
                            && b.tabs.get(&t).is_some_and(|t| t.url.is_empty())
                        {
                            b.open_panel(&w, "");
                        }
                    })
                });
                return;
            }
            match page {
                Some(page) => window.focus(&page.focus_handle(cx), cx),
                None if bar_was_open => window.focus(&self.focus, cx),
                None => {}
            }
        }
    }

    /// Trackpad paging, or the mouse wheel's 1 pt threshold, 49 ms burst and 250 ms cooldown.
    pub fn swipe(&mut self, event: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        use gpui::ScrollPhase;
        if matches!(
            event.gesture_phase,
            ScrollPhase::MayBegin | ScrollPhase::Began
        ) {
            self.begin_swipe(event, cx);
            return;
        }
        if event.gesture_phase != ScrollPhase::None
            || event.momentum_phase != ScrollPhase::None
            || crate::library::sidebar_section(&self.id, cx).is_some()
        {
            return;
        }
        let delta = event.delta.pixel_delta(px(1.));
        let (dx, dy) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
        if dx.abs() <= dy.abs() {
            return;
        }
        if let Some(step) = self.swipe.push(-dx, crate::motion::now()) {
            self.pager_step(step, cx);
        }
    }

    /// ⌃⇥ (spaceSwitcher.ts switcherStep): the first press picks the previous tab and shows the list a moment later;
    /// each next moves along it. Letting go of ⌃ switches.
    fn step_switcher(&mut self, backward: bool, cx: &mut Context<Self>) {
        if let Some((ids, index, _)) = self.switcher.as_mut() {
            let n = ids.len();
            *index = if backward {
                (*index + n - 1) % n
            } else {
                (*index + 1) % n
            };
            return cx.notify();
        }
        let ids = self.shell.read(cx).store.recent_tab_ids(&self.id);
        if ids.len() < 2 {
            return;
        }
        let index = if backward { ids.len() - 1 } else { 1 };
        self.switcher = Some((ids, index, false));
        switcher::capture(true);
        self.switcher_generation += 1;
        let generation = self.switcher_generation;
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(140))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.switcher_generation == generation
                    && let Some((_, _, visible)) = this.switcher.as_mut()
                {
                    *visible = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn finish_switcher(&mut self, cx: &mut Context<Self>) {
        let Some((ids, index, _)) = self.switcher.take() else {
            return;
        };
        switcher::capture(false);
        if let Some(tab) = ids.get(index).cloned() {
            let (shell, w) = (self.shell.clone(), self.id.clone());
            update_store(&shell, cx, |b| b.activate(&tab, Some(&w)));
        }
        cx.notify();
    }

    fn render_switcher(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (ids, index, visible) = self.switcher.as_ref()?;
        if !visible {
            return None;
        }
        let rows: Vec<gpui::AnyElement> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let (title, profile, url, icon, custom) = {
                    let b = &self.shell.read(cx).store;
                    let t = b.tabs.get(id);
                    (
                        t.map(sidebar::tab_title).unwrap_or_default(),
                        t.map(|t| b.engine_profile(&t.space_id)).unwrap_or_default(),
                        t.map(|t| t.url.clone()).unwrap_or_default(),
                        t.and_then(|t| t.favicon.clone()),
                        t.and_then(|t| t.custom_icon.clone()),
                    )
                };
                let image = self.shell.update(cx, |shell, _| {
                    shell.engine.favicon(&profile, &url, icon.as_deref())
                });
                let selected = i == *index;
                div()
                    .id(("switcher", i))
                    .h(px(40.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(10.))
                    .when(selected, |d| {
                        d.bg(color(if theme.dark {
                            "rgba(255,255,255,0.3)"
                        } else {
                            "rgba(0,0,0,0.18)"
                        }))
                        .border(px(0.5))
                        .border_color(color(if theme.dark {
                            "rgba(255,255,255,0.15)"
                        } else {
                            "rgba(0,0,0,0.1)"
                        }))
                    })
                    .child(crate::command_bar::tab_icon(
                        custom.as_deref(),
                        image,
                        &url,
                        18.,
                        theme,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(17.))
                                    .text_size(px(13.))
                                    .font_weight(if selected {
                                        gpui::FontWeight::MEDIUM
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .child(crate::site::fade_text(title)),
                            )
                            .when(!url.is_empty(), |d| {
                                d.child(
                                    div()
                                        .h(px(14.))
                                        .text_size(px(11.))
                                        .text_color(color(&theme.text_secondary))
                                        .child(crate::site::fade_text(
                                            bay_core::input::suggest::display_url(&url),
                                        )),
                                )
                            }),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && let Some((_, index, _)) = this.switcher.as_mut() {
                            *index = i;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            if let Some((_, index, _)) = this.switcher.as_mut() {
                                *index = i;
                            }
                            this.commit_switcher(window, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div().w(px(400.)).occlude().child(
                            div()
                                .rounded(px(16.))
                                .bg(color(&theme.panel))
                                .border(px(0.5))
                                .border_color(color(&theme.panel_border))
                                .shadow(vec![gpui::BoxShadow {
                                    color: gpui::hsla(
                                        0.,
                                        0.,
                                        0.,
                                        theme.panel_shadow_opacity as f32,
                                    ),
                                    offset: gpui::point(px(0.), px(12.)),
                                    blur_radius: px(28.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .child(
                                    div()
                                        .p(px(8.))
                                        .flex()
                                        .flex_col()
                                        .text_color(color(&theme.text_primary))
                                        .child(
                                            div()
                                                .px(px(8.))
                                                .pb(px(6.))
                                                .pt(px(2.))
                                                .text_size(px(11.))
                                                .line_height(px(13.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(color(&theme.text_tertiary))
                                                .child("Recent Tabs"),
                                        )
                                        .children(rows),
                                ),
                        ),
                    ),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    /// Shows the hidden sidebar over the page.
    fn show_peek(&mut self, cx: &mut Context<Self>) {
        self.peek_hide = None;
        self.peek_out = true;
        self.peek_target = true;
        cx.notify();
    }

    /// Hides it a moment later (PEEK_HIDE_DELAY_MS), unless the pointer comes back meanwhile.
    fn hide_peek(&mut self, cx: &mut Context<Self>) {
        if !self.peek_out || self.peek_hide.is_some() {
            return;
        }
        self.peek_hide = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.peek_hide = None;
                if !this.pointer_in_peek {
                    this.peek_target = false;
                    cx.notify();
                }
            });
        }));
    }

    /// Shows the hidden window buttons while the pointer is at the top edge or on them, and a moment longer.
    fn hover_caption(&mut self, area: CaptionArea, hovered: bool, cx: &mut Context<Self>) {
        self.caption_pointer[area as usize] = hovered;
        if hovered {
            self.caption_hide = None;
            if !self.caption_hover {
                self.caption_hover = true;
                crate::diagnostics::hit("window_controls_revealed");
                cx.notify();
            }
        } else if self.caption_hover && self.caption_hide.is_none() {
            self.caption_hide = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    this.caption_hide = None;
                    if this.caption_pointer == [false; 2] {
                        this.caption_hover = false;
                        cx.notify();
                    }
                });
            }));
        }
    }

    /// Moves rather than hover starts, which don't come again when the pointer returns to where it left the window.
    fn track_caption(
        element: gpui::Stateful<gpui::Div>,
        area: CaptionArea,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        element
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.hover_caption(area, true, cx)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !hovered {
                    this.hover_caption(area, false, cx);
                }
            }))
            .on_mouse_exit(cx.listener(move |this, _, _, cx| this.hover_caption(area, false, cx)))
    }

    /// What the hidden bar's buttons stand on when they float over the page.
    fn caption_backdrop(
        &self,
        theme: &bay_theme::Theme,
        height: f32,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let room = crate::platform::caption::room();
        [("left", room.left), ("right", room.right)]
            .into_iter()
            .filter(|(_, width)| *width > 0.)
            .map(|(side, width)| {
                div()
                    .id(gpui::SharedString::from(format!("caption-backdrop-{side}")))
                    .absolute()
                    .top_0()
                    .w(px(width))
                    .h(px(height))
                    .map(|d| {
                        if side == "left" {
                            d.left_0().rounded_br(px(layout::CARD_RADIUS))
                        } else {
                            d.right_0().rounded_bl(px(layout::CARD_RADIUS))
                        }
                    })
                    .bg(color(&theme.window_tint[0]))
                    .shadow_lg()
                    .occlude()
                    .map(|d| Self::track_caption(d, CaptionArea::Buttons, cx))
                    .into_any_element()
            })
            .collect()
    }

    /// Probes and direct view actions for a background test instance.
    pub fn parity_dev(
        &mut self,
        command: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command["do"].as_str() {
            Some("peek") => self.show_peek(cx),
            Some("hidePeek") => {
                self.pointer_in_peek = false;
                self.hide_peek(cx);
            }
            Some("focus") => self.focus_sidebar(window, cx),
            Some("reduceMotion") => {
                cx.set_reduce_motion(command["enabled"].as_bool().unwrap_or(false));
                cx.notify();
            }
            Some("cancelStripDrag") => {
                crate::tab_strip::drag::cancel(self, window, cx);
            }
            Some("cancelSidebarDrag") => {
                sidebar::drag_motion::cancel(self, window, cx);
            }
            Some("cancelSpaceDrag") => sidebar::space_switcher::release(self, false, cx),
            Some("resize") => {
                if let (Some(width), Some(height)) =
                    (command["width"].as_f64(), command["height"].as_f64())
                {
                    window.resize(gpui::size(px(width as f32), px(height as f32)));
                }
            }
            Some("live") => {
                let id = self.id.clone();
                crate::app::update_store(&self.shell, cx, |b| {
                    if let Some(tab) = b.active_tab_id(&id, None) {
                        b.update_live(
                            &tab,
                            bay_state::store::LivePatch {
                                is_loading: command["loading"].as_bool(),
                                progress: command["progress"].as_f64(),
                                can_go_back: command["back"].as_bool(),
                                can_go_forward: command["forward"].as_bool(),
                                ..Default::default()
                            },
                        );
                    }
                });
            }
            Some("snapshot") => {
                if let Some(path) = command["path"].as_str() {
                    match window
                        .render_to_image(1.)
                        .and_then(|image| image.save(path).map_err(Into::into))
                    {
                        Ok(()) => eprintln!("bay-dev window snapshot: {path}"),
                        Err(error) => eprintln!("bay-dev window snapshot: {error}"),
                    }
                }
            }
            _ => cx.notify(),
        }
    }

    /// The shown page's keyboard focus, else the window's.
    pub fn focus_handle_for_page(&self, cx: &App) -> FocusHandle {
        let shell = self.shell.read(cx);
        shell
            .store
            .active_tab_id(&self.id, None)
            .and_then(|id| shell.live(&id))
            .map_or_else(|| self.focus.clone(), |live| live.native.focus_handle(cx))
    }

    /// Renames the row (`t:`, `g:` or `f:`) in place: its field holds its name, selected, and takes the keyboard.
    pub fn begin_rename(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = {
            let b = &self.shell.read(cx).store;
            match key.split_once(':') {
                Some(("t", id)) => b
                    .tabs
                    .get(id)
                    .map(|t| t.custom_title.clone().unwrap_or_else(|| t.title.clone())),
                Some(("g", id)) => b.groups.get(id).map(|g| g.name.clone()),
                Some(("f", id)) => b.pinned_folders.get(id).map(|f| f.name.clone()),
                Some(("l", id)) => crate::live::folder_name(id),
                _ => None,
            }
        };
        let Some(name) = name else {
            return;
        };
        self.sidebar.renaming = Some(key.to_owned());
        self.rename_field
            .update(cx, |field, cx| field.set_text(name, cx));
        window.focus(&self.rename_field.focus_handle(cx), cx);
        cx.notify();
    }

    fn commit_rename(&mut self, _: &CommitRename, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.sidebar.renaming.take() else {
            return;
        };
        let text = self.rename_field.read(cx).text().trim().to_owned();
        if let Some(folder) = key.strip_prefix("l:") {
            crate::live::rename_folder(&crate::live::host(cx), &self.id, folder, &text, cx);
            return window.focus(&self.focus_handle_for_page(cx), cx);
        }
        let (shell, w) = (self.shell.clone(), self.id.clone());
        update_store(&shell, cx, |b| {
            b.record_sidebar_edit(Some(&w), |b| match key.split_once(':') {
                Some(("t", id)) => {
                    let title = b.tabs.get(id).map(|t| t.title.clone()).unwrap_or_default();
                    // A name that's the page's own (or nothing) is no name of its own.
                    let custom = (!text.is_empty() && text != title).then_some(text);
                    b.update_tab(
                        id,
                        bay_state::store::TabPatch {
                            custom_title: Some(custom),
                            ..Default::default()
                        },
                        None,
                    );
                }
                Some(("g", id)) => b.update_group(
                    id,
                    bay_state::store::GroupPatch {
                        name: Some(text),
                        ..Default::default()
                    },
                ),
                Some(("f", id)) if !text.is_empty() => {
                    b.update_pinned_folder(id, Some(text), None, None)
                }
                _ => {}
            })
        });
        window.focus(&self.focus_handle_for_page(cx), cx);
    }

    fn cancel_rename(&mut self, _: &CancelRename, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.renaming = None;
        window.focus(&self.focus_handle_for_page(cx), cx);
        cx.notify();
    }

    /// A view for each of the window's tabs showing one of the app's pages; those that went are let go.
    fn make_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.shell.read(cx).revision();
        if self.pages_at.replace(revision) == Some(revision) {
            return;
        }
        let shown: Vec<(String, &'static str)> = {
            let b = &self.shell.read(cx).store;
            b.tabs
                .values()
                .filter(|t| t.window_id == self.id)
                .filter_map(|t| {
                    Some((
                        t.id.clone(),
                        bay_state::model::internal_page_of(t.destination())?,
                    ))
                })
                .collect()
        };
        self.pages
            .keep(|tab, page| shown.iter().any(|(t, p)| t == tab && *p == page));
        let host: bay_pages::Host = self.host.clone();
        for (tab, page) in &shown {
            self.pages.view(&host, &self.id, tab, page, window, cx);
        }
    }

    fn plain_theme(&self, space: Option<&str>, window: &Window, cx: &App) -> Rc<Theme> {
        let dark = match self.shell.read(cx).store.settings.str("appearance") {
            Some("dark") => true,
            Some("light") => false,
            _ => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let look = LookInputs {
            contrast: crate::platform::a11y::increase_contrast(),
            app_dark: dark,
            ..Default::default()
        };
        theme_for_rc(&theme_key(
            &self.shell.read(cx).store,
            Some(&self.id),
            space,
            &look,
        ))
    }

    pub fn space_theme(&self, space: &str, window: &Window, cx: &App) -> Rc<Theme> {
        self.plain_theme(Some(space), window, cx)
    }

    pub fn theme(&self, window: &Window, cx: &App) -> Rc<Theme> {
        let offset = self.motion.pager_offset();
        if offset.abs() <= 0.001 {
            return self.plain_theme(None, window, cx);
        }
        // Between the two pages in view: the one nearer the shown space's, blended toward the next one out.
        let near = offset.trunc() as isize;
        let far = near + if offset > 0. { 1 } else { -1 };
        let fraction = (offset - near as f64).abs();
        let page = |d: isize| {
            let b = &self.shell.read(cx).store;
            self.motion
                .pager
                .selected
                .checked_add_signed(d)
                .and_then(|i| b.space_order.get(i))
                .cloned()
        };
        let mut theme = match page(near).filter(|_| near != 0) {
            Some(space) => self.space_theme(&space, window, cx),
            None => self.plain_theme(None, window, cx),
        };
        if let Some(space) = page(far) {
            Rc::make_mut(&mut theme)
                .blend_backdrop(&self.space_theme(&space, window, cx), fraction);
        }
        theme
    }

    fn shown_find_tab(&self, cx: &App) -> Option<String> {
        let b = &self.shell.read(cx).store;
        b.active_tab_id(&self.id, None)
            .filter(|id| b.find.get(id).is_some_and(|f| f.open))
    }

    /// The query changed: the page looks for it as it's typed.
    fn find_changed(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(tab) = self.shown_find_tab(cx) else {
            return;
        };
        let shell = self.shell.clone();
        shell.update(cx, |shell, cx| {
            let empty = query.is_empty();
            shell.store.set_find(&tab, |find| {
                find.query.clone_from(&query);
                if empty {
                    find.count = None;
                    find.active = 0;
                }
            });
            if let Some(live) = shell.live(&tab) {
                live.page().find(&query, true, false);
            }
            shell.changed(cx);
        });
    }

    pub fn find_step(&mut self, tab: &str, forward: bool, cx: &mut Context<Self>) {
        let shell = self.shell.read(cx);
        let query = shell
            .store
            .find
            .get(tab)
            .map(|f| f.query.clone())
            .unwrap_or_default();
        if let Some(live) = shell.live(tab) {
            live.page().find(&query, forward, true);
        }
    }

    pub fn close_find(&mut self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tab = tab.to_owned();
        self.find_request = None;
        self.outline = None;
        self.find_note = None;
        let shell = self.shell.clone();
        shell.update(cx, |shell, cx| {
            shell.store.set_find(&tab, |find| {
                find.open = false;
                find.count = None;
                find.active = 0;
            });
            if let Some(live) = shell.live(&tab) {
                live.page().stop_finding(false);
                let native = live.native.clone();
                window.focus(&native.focus_handle(cx), cx);
            }
            shell.changed(cx);
        });
    }

    /// Replace (or Replace All) in the page's focused field (site/selection.ts replaceInField).
    pub fn replace_in_page(&mut self, tab: &str, all: bool, cx: &mut Context<Self>) {
        let shell = self.shell.read(cx);
        let Some(query) = shell
            .store
            .find
            .get(tab)
            .map(|f| f.query.clone())
            .filter(|q| !q.is_empty())
        else {
            return;
        };
        let Some(live) = shell.live(tab) else {
            return;
        };
        let replacement = self.replace_field.read(cx).text().to_owned();
        let args = serde_json::to_string(&(query.clone(), replacement, all)).unwrap_or_default();
        let code = format!(
            "({})({})",
            include_str!(concat!(env!("OUT_DIR"), "/replace.js")),
            &args[1..args.len() - 1]
        );
        let view = cx.entity().downgrade();
        let tab = tab.to_owned();
        let async_cx = cx.to_async();
        live.page().evaluate(&code, move |answer| {
            let result: Option<serde_json::Value> =
                answer.and_then(|a| serde_json::from_str(&a).ok());
            let field = result
                .as_ref()
                .and_then(|r| r["field"].as_bool())
                .unwrap_or(false);
            let count = result
                .as_ref()
                .and_then(|r| r["count"].as_u64())
                .unwrap_or(0);
            let note = if !field {
                Some(("Not in a text field".to_owned(), true))
            } else if all || count == 0 {
                Some((
                    if count > 0 {
                        format!("{count} replaced")
                    } else {
                        "No matches".to_owned()
                    },
                    count == 0,
                ))
            } else {
                None
            };
            let _ = view.update(&mut async_cx.clone(), |this, cx| {
                this.find_note = note;
                this.find_note_version += 1;
                let version = this.find_note_version;
                if this.find_note.is_some() {
                    cx.spawn(async move |view, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(2200))
                            .await;
                        let _ = view.update(cx, |this, cx| {
                            if this.find_note_version == version {
                                this.find_note = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                if let Some(live) = this.shell.read(cx).live(&tab) {
                    live.page().find(&query, true, false);
                }
                cx.notify();
            });
        });
    }

    fn on_close_find(&mut self, _: &CloseFind, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.shown_find_tab(cx) {
            self.close_find(&tab, window, cx);
        }
    }

    fn on_find_next(&mut self, _: &FindNext, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.shown_find_tab(cx) {
            self.find_step(&tab, true, cx);
        }
    }

    fn on_find_previous(&mut self, _: &FindPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.shown_find_tab(cx) {
            self.find_step(&tab, false, cx);
        }
    }
}

impl Focusable for BrowserWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut timing = self.layout_timing.begin();
        let _render = crate::diagnostics::span("render");
        let period = crate::telemetry::epoch();
        if self
            .frame_pending
            .replace(period)
            .is_some_and(|prior| Some(prior) == period)
        {
            crate::diagnostics::replaced_frame();
        }
        self.sync_pager(cx);
        // Sample once before deriving the backdrop, rows and footer for this frame.
        self.motion.pager.frame(crate::motion::now());
        let theme = self.theme(window, cx);
        let library_host = crate::library_host::host(&self.shell);
        crate::boosts::follow(&library_host, &self.id, &theme, cx);
        if theme.glass != self.see_through {
            self.see_through = theme.glass;
            window.set_background_appearance(if theme.glass {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            });
        }
        let placeholder = color(&theme.placeholder);
        if self.last_placeholder != Some(placeholder) {
            self.last_placeholder = Some(placeholder);
            for field in [&self.find_field, &self.replace_field] {
                field.update(cx, |field, cx| field.style(placeholder.into(), 14., cx));
            }
            self.rename_field
                .update(cx, |field, cx| field.style(placeholder.into(), 13., cx));
        }
        let plugin_profile = {
            let shell = self.shell.read(cx);
            let b = &shell.store;
            bay_runtime::plugin_browser::window_scope(b, &self.id)
                .ok()
                .filter(|_| {
                    !b.active_tab_id(&self.id, None)
                        .is_some_and(|id| crate::plugin_host::needs_card(shell, &id, cx))
                })
                .map(|(_, p)| p)
        };
        if let Some((root, acquired)) = crate::plugins::ui::root(
            &self.id,
            plugin_profile.as_deref(),
            self.host.as_ref(),
            &theme,
            window,
            cx,
        ) {
            // The old focused node may have belonged to the sidebar or a native page.
            // Give keyboard traversal a starting point only when ownership changes.
            if acquired {
                window.focus(&self.focus, cx);
            }
            return div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .bg(color(&theme.card))
                .text_color(color(&theme.text_primary))
                .key_context(crate::plugins::recovery::window_context(&self.id))
                .track_focus(&self.focus)
                .on_key_down(crate::platform::a11y::tab_navigation)
                .child(root)
                .when(self.command_bar.read(cx).visible(cx), |r| {
                    r.child(self.command_bar.clone())
                })
                .children(crate::toast::toast_layer(self, &theme, cx))
                .children(crate::cli::control_pill_layer(&theme, window, cx))
                .children(crate::onboarding::overlay(&self.id, cx))
                .children(crate::prompts::dialog_overlay(&self.id, cx))
                .into_any_element();
        }
        let docks =
            crate::plugins::ui::docks(&self.id, plugin_profile.as_deref(), &theme, window, cx);
        // Hiding the tabs also puts away the Library (App.tsx).
        let tabs_visible = {
            let b = &self.shell.read(cx).store;
            b.windows.get(&self.id).is_some_and(|w| {
                w.sidebar_open
                    && w.tab_layout.as_deref().or(b.settings.str("tabLayout")) != Some("top")
            })
        };
        if !tabs_visible && crate::library::sidebar_section(&self.id, cx).is_some() {
            crate::library::toggle_library(&library_host, &self.id, cx);
        }
        // The Library in the sidebar's place, wider (components/library/LibrarySidebar.tsx).
        let current_library = crate::library::shown_sidebar(&library_host, &self.id, window, cx);
        if self.animating(cx) {
            window.request_animation_frame();
        }
        let extension_panel = crate::extensions::side_panel::render(self, &theme, window, cx);
        let plugin_panel = bay_plugins_ui::panel::render(&self.id, &theme, cx);
        let panel_room = [&extension_panel, &plugin_panel]
            .into_iter()
            .flatten()
            .map(|(room, _)| *room)
            .sum();
        let extension_overlays = crate::extensions::overlays::render(&self.id, &theme, window, cx);
        sidebar::settle_resize(self, cx);
        let shell = self.shell.read(cx);
        let b = &shell.store;
        let Some(w) = b.windows.get(&self.id) else {
            return div().size_full().into_any_element();
        };
        let fullscreen_page = b
            .active_tab_id(&self.id, None)
            .is_some_and(|id| shell.pages_fullscreen(&id));
        let tab_layout_top = w.tab_layout.as_deref().or(b.settings.str("tabLayout")) == Some("top");
        if tab_layout_top {
            self.motion.page_width = f32::from(window.viewport_size().width);
        }
        let right = b.settings.str("sidebarPosition") == Some("right") && !tab_layout_top;
        let w_sidebar_open = w.sidebar_open;
        let sidebar_open = w.sidebar_open && !fullscreen_page && !tab_layout_top;
        let address_in_sidebar = b.settings.str("addressBar") == Some("sidebar") && !tab_layout_top;
        let panel_open = b.window_ui.get(&self.id).is_some_and(|ui| ui.panel.open);
        let small = w.is_small();
        let sidebar_width = b
            .settings
            .value("sidebarWidth")
            .and_then(|v| v.as_f64())
            .map_or(layout::SIDEBAR_WIDTH, |v| v as f32);
        let tabs_width = self.sidebar.live_width.map_or(sidebar_width, |w| w as f32);
        let now = crate::motion::now();
        let library =
            self.motion
                .library
                .follow(current_library, tabs_width, now, cx.reduce_motion());
        if library.moving {
            window.request_animation_frame();
        }
        let sidebar_width = library.width;
        let dock = self.motion.sidebar_dock.get_or_insert_with(|| {
            bay_runtime::sidebar_motion::Slide::new(if sidebar_open { 1. } else { 0. })
        });
        dock.set_target(if sidebar_open { 1. } else { 0. }, now, cx.reduce_motion());
        let dock_progress = dock.value(now) as f32;
        let dock_mounted = sidebar_open || dock.moving(now);
        if dock.moving(now) {
            window.request_animation_frame();
        }
        let slot = if small && !fullscreen_page {
            crate::little_bay::INSET
        } else if dock_mounted && !tab_layout_top {
            layout::CARD_INSET + dock_progress * (sidebar_width - layout::CARD_INSET)
        } else if fullscreen_page {
            0.
        } else {
            layout::CARD_INSET
        };
        let panel_room = if fullscreen_page { 0. } else { panel_room };
        let viewport = window.viewport_size();
        let viewport_width = f32::from(viewport.width);
        let caption_layout = crate::platform::caption::layout();
        let caption = crate::platform::caption::browser_caption_metrics(
            &caption_layout,
            fullscreen_page,
            small,
            tab_layout_top,
            w_sidebar_open,
            right,
            address_in_sidebar,
            b.settings.flag("hideWindowControls") == Some(true),
            crate::little_bay::BAR_HEIGHT,
            card::TOOLBAR_HEIGHT,
        );
        let caption_bar = caption.caption_bar;
        let drag_gap = if fullscreen_page || small || caption_bar {
            0.
        } else {
            layout::top_drag_gap(tab_layout_top, w_sidebar_open, address_in_sidebar)
        };
        let (top, bottom, end) = if fullscreen_page {
            (0., 0., 0.)
        } else if small {
            // Little Bay: its bar over the one page card.
            use crate::little_bay::{BAR_HEIGHT, INSET};
            (BAR_HEIGHT, INSET, INSET)
        } else if tab_layout_top && w_sidebar_open {
            (
                layout::TOP_STRIP_HEIGHT,
                layout::CARD_INSET,
                layout::CARD_INSET,
            )
        } else if caption_bar {
            (caption.height, layout::CARD_INSET, layout::CARD_INSET)
        } else {
            (drag_gap, layout::CARD_INSET, layout::CARD_INSET)
        };
        // The hidden bar's buttons come back over the page while the pointer is at the top edge. Windows' host watches
        // its own band, as the edge there is the frame's to resize.
        if !caption.floating {
            self.caption_hover = false;
            self.caption_pointer = [false; 2];
        }
        let caption_shown =
            !caption.floating || self.caption_hover || crate::platform::caption::revealed(&self.id);
        let caption_band = match (caption.floating, caption_shown) {
            (false, _) => 0.,
            (true, false) => layout::CARD_TOP,
            (true, true) => caption.height,
        };
        let caption_buttons = (!fullscreen_page)
            .then(|| {
                let shell = self.shell.clone();
                let window_id = self.id.clone();
                crate::platform::caption::render_buttons(
                    &self.id,
                    &theme,
                    viewport_width,
                    caption.height,
                    caption.glyph_center,
                    caption_band,
                    !caption_shown,
                    window,
                    move |_, cx| {
                        shell.update(cx, |shell, cx| {
                            crate::commands::run_for_window(shell, &window_id, "closeWindow", cx);
                        });
                    },
                )
            })
            .flatten();
        let caption_backdrop = if caption.floating && caption_buttons.is_some() {
            self.caption_backdrop(&theme, caption.height, cx)
        } else {
            Vec::new()
        };
        self.report_bands = (slot, top, right);
        let card_layout = CardLayout {
            width: (f32::from(viewport.width) - slot - end - panel_room - docks.width).max(0.),
            height: (f32::from(viewport.height) - top - bottom - docks.height).max(0.),
            tab_layout_top,
            sidebar_open: w.sidebar_open,
            sidebar_right: right,
            address_in_sidebar,
            small,
        };
        self.card_size = (card_layout.width as f64, card_layout.height as f64);
        if !cx.has_active_drag() {
            self.split_drop = None;
        }
        // The hidden sidebar: its edge shows it over the page, as does ⌥ held (showSidebarOnOption).
        let can_peek = !w_sidebar_open && !fullscreen_page && !small;
        if !can_peek {
            self.peek_target = false;
        }
        self.motion.sidebar_peek.set_target(
            if can_peek && self.peek_target { 1. } else { 0. },
            now,
            cx.reduce_motion(),
        );
        let peek_progress = self.motion.sidebar_peek.value(now) as f32;
        sidebar::dev::record(|| {
            serde_json::json!({
                "at": now, "window": self.id,
                "viewport": [f32::from(viewport.width), f32::from(viewport.height)],
                "dock": dock_progress, "peek": peek_progress,
                "peekLive": self.peek_out, "peekTarget": self.peek_target,
                "slot": slot, "sidebarWidth": sidebar_width,
                "reduced": cx.reduce_motion(), "keyboard": self.sidebar.keyboard_row,
            })
        });
        if self.motion.sidebar_peek.moving(now) {
            window.request_animation_frame();
        } else if !self.peek_target {
            self.peek_out = false;
        }
        // Resolve both layers before the native buttons, including the last
        // frame where the peek unmounts and there may be no further redraw.
        use bay_runtime::sidebar_motion::SidebarFrame;
        let dock_frame = SidebarFrame::dock(dock_progress, sidebar_width, layout::CARD_INSET);
        let peek_frame = SidebarFrame::peek(peek_progress, sidebar_width);
        let peeking = can_peek && self.peek_out;
        let lights = {
            use crate::platform::shell::LightsMode;
            let in_sidebar = b.settings.str("addressBar") == Some("sidebar");
            let fullscreen = window.is_fullscreen();
            let follows_sidebar = address_in_sidebar && !small && !fullscreen;
            let header = if peeking { peek_frame } else { dock_frame };
            let opacity = if follows_sidebar { header.opacity } else { 1. };
            let mode = if opacity == 0. {
                LightsMode::Hidden
            } else if tab_layout_top && !w_sidebar_open && in_sidebar && !small && !fullscreen {
                LightsMode::Hover
            } else {
                LightsMode::Shown
            };
            let center = if small && !fullscreen_page {
                Some(crate::little_bay::LIGHTS_CENTER)
            } else if mode == LightsMode::Hover {
                Some((20., 14.))
            } else if tab_layout_top && !fullscreen_page && !small {
                Some(crate::tab_strip::LIGHTS_CENTER)
            } else if follows_sidebar && opacity > 0. {
                let left = header.left(right, viewport_width, sidebar_width);
                let top = if peeking { layout::CARD_TOP } else { 0. };
                Some((
                    f64::from(((left + 25.) * 2.).round() / 2.),
                    f64::from(top + 27.),
                ))
            } else {
                None
            };
            crate::app::Lights {
                mode,
                center,
                opacity,
                color: {
                    let c = color(&theme.window_tint[0]);
                    [c.r, c.g, c.b, c.a]
                },
            }
        };
        let sidebar = (dock_mounted && !small && !tab_layout_top).then(|| {
            let tabs = timing.sidebar(|| sidebar::render(self, &theme, tabs_width, window, cx));
            let slide = sidebar::library_slide::render(&library, tabs, tabs_width, right);
            self.sidebar_swipe_area(slide, cx)
        });
        let peek = peeking.then(|| {
            if tab_layout_top {
                let width = (f32::from(viewport.width) - 13.).max(0.);
                crate::tab_strip::render_floating(self, &theme, width, window, cx)
            } else {
                let tabs = timing.sidebar(|| sidebar::render(self, &theme, tabs_width, window, cx));
                let slide = sidebar::library_slide::render(&library, tabs, tabs_width, right);
                self.sidebar_swipe_area(slide, cx)
            }
        });
        // Sidebar layout can start a fold after the earlier motion step.
        if crate::live::motion::moving(&self.id) {
            window.request_animation_frame();
        }
        let strip = (tab_layout_top && w_sidebar_open && !fullscreen_page && !small)
            .then(|| crate::tab_strip::render(self, &theme, window, cx));
        let little_bay_bar = (small && !fullscreen_page)
            .then(|| crate::little_bay::bar(self, &theme, viewport_width, cx));
        if crate::little_bay::moving(&self.id) {
            window.request_animation_frame();
        }
        let card = timing.content(|| {
            self.make_pages(window, cx);
            card::render(self, &theme, &card_layout, window, cx)
        });
        let switcher = self.render_switcher(&theme, cx);
        // The hovered row's card, beside the sidebar or its peek.
        let hover_card = if window.is_window_active()
            && (sidebar_open
                || (can_peek && self.peek_out)
                || (strip.is_some() && !crate::tab_strip::drag::is_active(&self.id)))
        {
            let edge = if sidebar_open { 0. } else { 6. };
            let left = if right {
                viewport_width - edge - sidebar_width
            } else {
                edge
            };
            self.render_hover_card(&theme, left, sidebar_width, right, viewport_width, cx)
        } else {
            None
        };
        let meeting_alert = crate::calendar::alert::render(
            self,
            &theme,
            sidebar_open.then_some(if right {
                viewport_width - sidebar_width
            } else {
                0.
            }),
            sidebar_width,
            right,
            viewport_width,
            cx,
        );
        let size = (viewport_width, f32::from(viewport.height));
        let media_tabs = crate::media::session_list(self, &theme, size, right, cx);
        // Site Controls from the sidebar's address field (SidebarSiteControls).
        let site_controls = (sidebar_open && address_in_sidebar)
            .then(|| {
                let left = if right {
                    viewport_width - sidebar_width
                } else {
                    0.
                };
                let size = (viewport_width, f32::from(viewport.height));
                crate::site::sidebar_controls(self, &theme, left, sidebar_width, size, cx)
            })
            .flatten();
        let id = self.id.clone();
        self.shell
            .update(cx, |shell, _| shell.set_lights(&id, lights));
        let content = div()
            .flex_1()
            .h_full()
            .pt(px(top))
            .pb(px(bottom))
            .when(right, |c| c.pl(px(end)))
            .when(!right, |c| c.pr(px(end)))
            .flex()
            .flex_row()
            .children(docks.left)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .children(docks.top)
                    .child(div().flex_1().min_h_0().w_full().child(card))
                    .children(docks.bottom),
            )
            .children(docks.right)
            .children(
                extension_panel
                    .into_iter()
                    .chain(plugin_panel)
                    .filter(|_| !fullscreen_page)
                    .map(|(_, panel)| panel),
            );
        let live_icon = crate::live_host::icons::render(self, &theme, cx);
        let shown_width = if sidebar_open { sidebar_width } else { 0. };
        div()
            .relative()
            .size_full()
            .flex()
            .when(right, |root| root.flex_row_reverse())
            .when(!right, |root| root.flex_row())
            .text_color(color(&theme.text_primary))
            .key_context(crate::plugins::recovery::window_context(&self.id))
            // Tabs dragged out of the window and let go there: another window takes them, or a new one opens.
            .on_drag_move::<sidebar::SidebarDrag>(cx.listener(
                |this, event: &gpui::DragMoveEvent<sidebar::SidebarDrag>, window, cx| {
                    let drag = event.drag(cx).clone();
                    crate::tab_strip::drag::incoming::pointer(this, &drag, &event.event, cx);
                    crate::tab_strip::drag::incoming::external(
                        this,
                        &drag,
                        &event.event,
                        window,
                        cx,
                    );
                    crate::tab_strip::drag::pointer_move(this, &event.event, window, cx);
                    this.drag_out = match &drag.source {
                        bay_runtime::sidebar::DragSource::Tabs { ids, .. }
                            if drag.window_id == this.id =>
                        {
                            Some(ids.clone())
                        }
                        _ => None,
                    };
                },
            ))
            .child(self.drag_events(cx))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if this.sidebar.overview.is_open() && !crate::prompts::is_asking(&this.id, cx) {
                        this.hide_overview(window, cx);
                        cx.stop_propagation();
                    }
                    this.hint_modifiers(gpui::Modifiers::default(), cx);
                    this.dismiss_hover(cx);
                }
            }))
            .on_action(cx.listener(Self::on_close_find))
            .on_key_down(
                cx.listener(|this, event, window, cx| this.switcher_key(event, window, cx)),
            )
            .on_key_down(crate::platform::a11y::tab_navigation)
            .capture_any_mouse_up(cx.listener(|this, _, _, cx| this.switcher_mouse_up(cx)))
            .on_action(cx.listener(Self::on_find_next))
            .on_action(cx.listener(Self::on_find_previous))
            .on_action(cx.listener(Self::undo_edit))
            .on_action(cx.listener(Self::commit_rename))
            .on_action(cx.listener(Self::cancel_rename))
            .child(WindowBackdrop::new(&theme))
            .track_focus(&self.focus)
            .child(
                div()
                    .h_full()
                    .w(px(slot))
                    .flex_none()
                    .relative()
                    .children(sidebar.map(|sidebar| {
                        div()
                            .absolute()
                            .top(px(if caption.sidebar_under_caption {
                                caption.height
                            } else {
                                0.
                            }))
                            .bottom_0()
                            .w(px(sidebar_width))
                            .left(px(if right { 0. } else { dock_frame.inset }))
                            .opacity(dock_frame.opacity)
                            .child(sidebar)
                    })),
            )
            .child(content)
            .children(strip)
            .children(little_bay_bar)
            // Use only the space above the page, leaving the sidebar header to its own controls
            // unless the sidebar itself sits underneath the caption strip.
            .when(caption_bar || drag_gap > 0., |root| {
                root.child(
                    div()
                        .id(if caption_bar {
                            "caption-drag-bar"
                        } else {
                            "drag-top"
                        })
                        .absolute()
                        .top_0()
                        .h(px(top))
                        .left(px(if right || caption.sidebar_under_caption {
                            0.
                        } else {
                            shown_width
                        }))
                        .right(px(if !right || caption.sidebar_under_caption {
                            0.
                        } else {
                            shown_width
                        }))
                        .when(caption.floating, |d| {
                            Self::track_caption(d, CaptionArea::Edge, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |event, window, _| {
                            if event.click_count == 2 {
                                window.zoom_window();
                            } else {
                                crate::diagnostics::hit("top_edge_move_requests");
                                window.start_window_move();
                            }
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            crate::platform::caption::on_titlebar_right_click,
                        ),
                )
            })
            .children(caption_backdrop)
            .children(caption_buttons)
            .children(self.space_panel.clone())
            .children(self.bookmark_dialog.clone().inspect(|dialog| {
                dialog.update(cx, |d, _| {
                    d.anchor = crate::pages::bookmark_dialog::Anchor {
                        under_field: w_sidebar_open && !tab_layout_top,
                        right,
                        sidebar_width,
                    };
                });
            }))
            .children(switcher)
            .children(hover_card)
            .children(meeting_alert)
            .children(site_controls)
            .when(can_peek, |root| {
                let strip = div()
                    .id("peek-strip")
                    .absolute()
                    .when(tab_layout_top, |d| {
                        d.top_0().left(px(78.)).right_0().h(px(6.))
                    })
                    .when(!tab_layout_top, |d| {
                        d.top(px(layout::SIDEBAR_HEADER))
                            .bottom_0()
                            .w(px(8.))
                            .when(right, |d| d.right_0())
                            .when(!right, |d| d.left_0())
                    })
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.show_peek(cx)
                        } else {
                            this.hide_peek(cx)
                        }
                    }));
                root.child(strip)
            })
            .when_some(peek, |root, peek| {
                let tint = color(&theme.window_tint[0]);
                if tab_layout_top {
                    return root
                        .child(
                            div()
                                .id("strip-peek-away")
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(50.))
                                .bottom_0()
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.pointer_in_peek = false;
                                    this.hide_peek(cx);
                                })),
                        )
                        .child(
                            div()
                                .id("tab-strip-peek")
                                .absolute()
                                .left(px(6.))
                                .right(px(6.))
                                .top(px(4. - (1. - peek_progress) * 54.))
                                .h(px(46.))
                                .rounded(px(12.))
                                .bg(tint)
                                .border(px(0.5))
                                .border_color(color(&theme.panel_border))
                                .shadow(vec![gpui::BoxShadow {
                                    color: gpui::black().opacity(theme.panel_shadow_opacity as f32),
                                    offset: gpui::point(px(0.), px(6.)),
                                    blur_radius: px(20.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .opacity(peek_progress)
                                .occlude()
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.pointer_in_peek = *hovered;
                                    if *hovered {
                                        this.show_peek(cx);
                                    } else {
                                        this.hide_peek(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .top(px(2.))
                                        .h(px(42.))
                                        .child(peek),
                                ),
                        );
                }
                root.child(
                    // The rest of the window hides it: the pointer reaching the page, or a click there.
                    div()
                        .id("peek-away")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .when(right, |d| d.left_0().right(px(6. + sidebar_width)))
                        .when(!right, |d| d.right_0().left(px(6. + sidebar_width)))
                        .on_mouse_move(cx.listener(|this, _, _, cx| {
                            this.pointer_in_peek = false;
                            this.hide_peek(cx);
                        }))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.pointer_in_peek = false;
                                this.peek_target = false;
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("sidebar-peek")
                        .absolute()
                        .top(px(if caption_bar {
                            caption.height
                        } else {
                            layout::CARD_TOP
                        }))
                        .bottom(px(layout::CARD_INSET))
                        .w(px(sidebar_width))
                        .when(right, |d| d.right(px(peek_frame.inset)))
                        .when(!right, |d| d.left(px(peek_frame.inset)))
                        .rounded(px(12.))
                        .overflow_hidden()
                        .bg(tint)
                        .border(px(0.5))
                        .border_color(color(&theme.panel_border))
                        .shadow_lg()
                        .occlude()
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            this.pointer_in_peek = *hovered;
                            if *hovered {
                                this.show_peek(cx)
                            } else {
                                this.hide_peek(cx)
                            }
                        }))
                        .opacity(peek_frame.opacity)
                        .child(peek),
                )
            })
            .on_modifiers_changed(cx.listener(
                move |this, event: &gpui::ModifiersChangedEvent, window, cx| {
                    this.hint_modifiers(event.modifiers, cx);
                    this.switcher_modifiers(event, window, cx);
                    let option_shows = this
                        .shell
                        .read(cx)
                        .store
                        .settings
                        .value("showSidebarOnOption")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    if !cfg!(target_os = "macos") || !can_peek || !option_shows {
                        return;
                    }
                    let only_option = event.modifiers.alt
                        && !event.modifiers.platform
                        && !event.modifiers.control
                        && !event.modifiers.shift;
                    if only_option {
                        this.show_peek(cx);
                    } else if !this.pointer_in_peek {
                        this.hide_peek(cx);
                    }
                },
            ))
            .children(extension_overlays)
            .children(self.download_flight(viewport, shown_width, right, tab_layout_top, &theme))
            .child(self.downloads_panel.clone())
            .children(media_tabs)
            .children(sidebar::drag_motion::landing(self))
            .children(sidebar::clear::render(self))
            .children(crate::sidebar::new_menu::render(self, &theme, cx))
            .when(
                // The deferred palette would cover a Space change confirmation.
                !(small && crate::prompts::is_asking(&self.id, cx))
                    && (panel_open || self.command_bar.read(cx).visible(cx)),
                |root| {
                    self.command_bar
                        .update(cx, |bar, _| bar.set_sidebar_width(shown_width));
                    root.child(self.command_bar.clone())
                },
            )
            .children(self.render_overview(&theme, cx))
            .children(live_icon)
            .children(crate::onboarding::overlay(&self.id, cx))
            .children(crate::prompts::dialog_overlay(&self.id, cx))
            .into_any_element()
    }
}
