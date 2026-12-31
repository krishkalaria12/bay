//! A browser window: the backdrop, the sidebar, the page card, and the command
//! bar over it. It draws from the shell's store and changes it through `app::update_store`.

use std::{collections::HashSet, rc::Rc};

use bay_runtime::sidebar_motion::PEEK_INSET;
use bay_theme::design::{Depth, Ground, TextRole, corner};
use bay_theme::{LookInputs, Theme, theme_for_rc, theme_key};
use bay_widgets::WindowBackdrop;
use bay_widgets::color;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{
    GlassState, SurfaceLook, SurfaceRole, frame_on_glass, glass_state, ink, shadow,
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, MouseButton, Pixels, Point, Window,
    WindowAppearance, WindowBackgroundAppearance, actions, div, prelude::*, px,
};

use crate::app::{Shell, update_store};
use crate::card::{self, CardLayout};
use crate::command_bar::CommandBar;
use crate::sidebar;

mod drag_input;
pub(crate) mod find;
mod outline;

#[path = "tab_switcher.rs"]
mod switcher;
pub(crate) use switcher::app_resigned;
pub(crate) use switcher::{start_switcher_capture, switcher_input};

actions!(bay_window, [CommitRename, CancelRename]);

pub use bay_widgets::layout;

/// The strip along the window's edge that brings the hidden sidebar or top tabs out.
const PEEK_EDGE: f32 = 8.;
const STRIP_PEEK_EDGE: f32 = 6.;
/// Where the traffic lights end, which the top tabs' edge leaves alone.
const STRIP_PEEK_LEFT: f32 = 78.;
/// The top tabs over the page: the window's edge to them, their box, and the tabs in it.
const STRIP_PEEK_TOP: f32 = 4.;
const STRIP_PEEK_HEIGHT: f32 = 46.;
const STRIP_PEEK_PAD: f32 = (STRIP_PEEK_HEIGHT - layout::TOP_STRIP_HEIGHT) / 2.;
const STRIP_PEEK_FOOT: f32 = STRIP_PEEK_TOP + STRIP_PEEK_HEIGHT;
/// How far up they slide away.
const STRIP_PEEK_TRAVEL: f32 = STRIP_PEEK_FOOT + 4.;

pub fn bind_keys(cx: &mut App) {
    crate::command_bar::bind_keys(cx);
    find::bind_keys(cx);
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
    /// Whether the window's background is see-through now, as the glass in it needs.
    see_through: bool,
    /// Whether this window's tools can be glass, as of its last look.
    tools: GlassState,
    /// New Space, or a space's name and look, at the sidebar's foot.
    pub space_panel: Option<Entity<crate::space_panel::SpacePanel>>,
    pub live_icon: Option<Entity<crate::icon_grid::IconGrid>>,
    /// A bookmark sheet or ⌘D's panel, when the shell asks this window for one.
    pub(crate) bookmark_dialog: Option<Entity<crate::pages::bookmark_dialog::BookmarkDialogView>>,
    /// The app's own pages its tabs show (bay://history…).
    pub pages: crate::pages::Pages,
    /// The store revision `pages` were made for.
    pages_at: Option<u64>,
    /// The ⌃⇥ switcher (sidebar/TabSwitcher.tsx), from its first press to letting go of ⌃.
    switcher: Option<switcher::TabSwitcher>,
    /// Its panel, which is still there while it fades out.
    switcher_panel: Option<switcher::Panel>,
    switcher_generation: u64,
    /// The tabs a drag from this window's sidebar holds, for a release outside the window.
    drag_out: Option<Vec<String>>,
    /// Escape cancels a drag before any key binding (a focused row's or field's) can take the key.
    _key_watch: gpui::Subscription,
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
    /// The top tabs' one keyboard stop (`tab_strip`), which Focus Sidebar goes to while tabs are across the top.
    pub strip_focus: FocusHandle,
    pub rename_field: Entity<TextInput>,
    /// Find on the shown tab: its field, and the request it was last focused for.
    pub find_field: Entity<TextInput>,
    pub replace_field: Entity<TextInput>,
    outline: Option<outline::Outline>,
    find_request: Option<(String, u64)>,
    /// The tab the last replace was in, and what it said ("3 replaced", "No matches").
    find_note: Option<(String, String)>,
    find_note_version: u64,
    pub(crate) card_size: (f64, f64),
    pub(crate) split_drop: Option<card::split_drop::Preview>,
    /// Where a divider drag started.
    pub divider_origin: Option<Point<Pixels>>,
    /// Each pane's bookmarks bar: cached overflow fit state keyed by `(bar, rev, other, width, font)`.
    pub bookmarks_fit: std::collections::HashMap<String, bay_runtime::bookmarks_bar::BarFit>,
    /// The pager's and the download flight's motion.
    pub motion: crate::motion::WindowMotion,
    /// The tabs the window showed when it opened: a blank one waits instead of opening the command bar.
    launch_tabs: HashSet<String>,
    bar_was_open: bool,
    layout_timing: bay_widgets::frames::LayoutTiming,
    activation_frame: Rc<std::cell::Cell<Option<(u64, u64)>>>,
    frame_pending: Rc<std::cell::Cell<Option<u64>>>,
    /// The rename field's placeholder color and text size, once given.
    last_rename_style: Option<(gpui::Rgba, bay_runtime::mods::TextSize)>,
    /// The only bands outside the page area a masked report may show.
    pub(crate) report_bands: (f32, f32, bool),
}

impl BrowserWindow {
    /// What the tools that float over this window's pages are made of: glass where it's on and can be.
    pub fn tools_look(&self, theme: &Theme) -> SurfaceLook {
        theme.surface(SurfaceRole::Popover, self.tools)
    }

    /// Escape during a drag: the strip's or the sidebar's lands back where it started, and an outgoing payload is
    /// dropped so letting go outside the window opens nothing. False when no drag was running.
    fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cancelled = crate::tab_strip::drag::cancel(self, window, cx)
            || sidebar::drag_motion::cancel(self, window, cx)
            || self.drag_out.is_some()
            || bay_parts::image_drag::dragging_image(window, cx);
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

    #[cfg(feature = "harness")]
    pub fn dev_overlay_state(&self, cx: &App) -> serde_json::Value {
        serde_json::json!({
            "palette": self.command_bar.read(cx).dev_state(cx),
            "overviewRenderedCards": self.sidebar.overview.rendered_cards,
            "switcher": self.switcher.as_ref().map(switcher::TabSwitcher::dev_state),
            "hover": self.sidebar.hover.as_ref().map(|h| format!("{:?}", h.target)),
            "findText": self.find_field.read(cx).text(),
            "chromiumPageInput": bay_runtime::page_interactions::CHROMIUM_INPUT.get(),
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
        cx.on_release(|view, cx| {
            crate::tidy::preview::forget(&view.id, cx);
            crate::platform::caption::forget(&view.id);
            if view.switcher.is_some() {
                switcher::capture(false);
            }
        })
        .detach();
        // What had the keyboard is gone: a control that hid the sidebar it was in, or a plugin's button that replaced
        // the layout. The nearest thing round it takes over, or the page, so Tab has somewhere to start from.
        cx.on_focus_lost(window, |this, window, cx| {
            let target = window.focus_lost_restore_target(cx).filter(|target| {
                *target != this.focus
                    || crate::plugins::ui::owns_window(&this.id)
                    || crate::prompts::is_asking(&this.id, cx)
            });
            let target = target.unwrap_or_else(|| this.focus_handle_for_page(cx));
            window.focus(&target, cx);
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
        let find_field = cx.new(|cx| TextInput::new(find::QUERY.name, cx));
        let replace_field = cx.new(|cx| TextInput::new(find::REPLACEMENT.name, cx));
        cx.subscribe_in(
            &find_field,
            window,
            |this, field, _: &TextChanged, _, cx| {
                let query = field.read(cx).text().to_owned();
                this.find_changed(query, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &replace_field,
            window,
            |this, field, _: &TextChanged, _, cx| {
                let Some(tab) = this.shown_find_tab(cx) else {
                    return;
                };
                let replacement = field.read(cx).text().to_owned();
                this.shell.update(cx, |shell, _| {
                    shell.store.set_find(&tab, |f| f.replacement = replacement);
                });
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
        let activation_frame = Rc::new(std::cell::Cell::new(None));
        let pending = activation_frame.clone();
        let owner = shell.downgrade();
        let field = command_bar.downgrade();
        let destination = id.clone();
        window
            .on_frame_presented(move |_, window, cx| {
                if let Some(ticket) = pending.take()
                    && let Some(owner) = owner.upgrade()
                {
                    let ready = field
                        .upgrade()
                        .and_then(|bar| bar.read(cx).input_focus_if_open(cx))
                        .is_some_and(|focus| focus.is_focused(window));
                    crate::diagnostics::submitted(owner.read(cx), &destination, ticket, ready);
                }
            })
            .detach();
        let downloads_panel = cx.new(|cx| {
            crate::pages::downloads_panel::DownloadsPanel::new(host.clone(), id.clone(), window, cx)
        });
        let view = cx.entity().downgrade();
        let handle = window.window_handle();
        let key_watch = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let key = &event.keystroke.key;
            let cancelled = view.update(cx, |this, cx| {
                this.hint_key(key, cx);
                key == "escape" && this.cancel_drag(window, cx)
            });
            if cancelled.unwrap_or(false) {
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
            tools: GlassState::Off,
            space_panel: None,
            live_icon: None,
            bookmark_dialog: None,
            bookmarks_fit: Default::default(),
            pages: crate::pages::Pages::default(),
            pages_at: None,
            swipe: Default::default(),
            switcher: None,
            switcher_panel: None,
            switcher_generation: 0,
            drag_out: None,
            _key_watch: key_watch,
            peek_out: false,
            peek_target: false,
            pointer_in_peek: false,
            peek_hide: None,
            caption_pointer: [false; 2],
            caption_hover: false,
            caption_hide: None,
            sidebar: sidebar::SidebarState::default(),
            sidebar_focus: cx.focus_handle().tab_stop(true),
            strip_focus: cx.focus_handle().tab_stop(true),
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
            activation_frame,
            frame_pending,
            last_rename_style: None,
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
        self.follow_closed_find(window, cx);
        // What a menu or command asked of this window's sidebar: a rename, or the keyboard.
        let (rename, focus, expand) = self.shell.update(cx, |shell, _| {
            let rename = shell
                .rename_request
                .take_if(|(w, _)| *w == self.id)
                .map(|(_, key)| key);
            let focus = shell
                .focus_sidebar_request
                .take_if(|(w, _)| *w == self.id)
                .map(|(_, direction)| direction);
            let expand = shell
                .expand_tab_search
                .take_if(|id| *id == self.id)
                .is_some();
            (rename, focus, expand)
        });
        if expand {
            self.command_bar.update(cx, |bar, cx| bar.expand_tabs(cx));
        }
        if let Some(direction) = focus {
            if let Some(reverse) = direction {
                return self.cycle_region(reverse, window, cx);
            }
            self.focus_tabs(window, cx);
        }
        let switch = self.shell.update(cx, |shell, _| {
            shell
                .switcher_request
                .take_if(|(w, _)| *w == self.id)
                .map(|(_, back)| back)
        });
        if let Some(backward) = switch {
            self.step_switcher(backward, window, cx);
        }
        self.follow_switcher(window, cx);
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
        let target = shell.find_target(&self.id);
        // A covered field is detached. Restore it on return even if the preview
        // never requested Find and the parent's request number hasn't changed.
        if self
            .find_request
            .as_ref()
            .is_some_and(|(owner, _)| target != Some(owner.as_str()))
        {
            self.find_request = None;
            self.outline = None;
        }
        let find = target.and_then(|id| b.find.get(id).map(|f| (id.to_owned(), f.clone())));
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
            let replacement = f.replacement.clone();
            // Opened with a query (⌘E, ⌘G with nothing found yet): the page looks for it at once.
            if !query.is_empty()
                && f.count.is_none()
                && let Some(live) = shell.live(&tab)
            {
                live.page().find(&query, true, false);
            }
            self.find_request = Some((tab.clone(), request));
            // It has the keyboard now: the tab's page doesn't take it at the next change.
            self.focused_tab.clone_from(&active);
            self.bar_was_open = false;
            self.load_outline(&tab, cx);
            self.find_field
                .update(cx, |field, cx| field.set_text(query, cx));
            self.replace_field
                .update(cx, |field, cx| field.set_text(replacement, cx));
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
                None => {
                    self.make_pages(window, cx);
                    let page = active.and_then(|id| self.pages.focus_handle(&id));
                    match page {
                        // A click in a split's other page has already focused what was clicked.
                        Some(page) if page.contains_focused(window, cx) => {}
                        Some(page) => window.focus(&page, cx),
                        None if bar_was_open => window.focus(&self.focus, cx),
                        None => {}
                    }
                }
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
                    .shadow(shadow(Depth::Raised, theme.dark))
                    .occlude()
                    .map(|d| Self::track_caption(d, CaptionArea::Buttons, cx))
                    .into_any_element()
            })
            .collect()
    }

    /// Probes and direct view actions for a background test instance.
    #[cfg(feature = "harness")]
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
            Some("focus") => self.focus_tabs(window, cx),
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

    /// The page panes in layout order, followed by the address field and tab list.
    fn cycle_region(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        let b = &self.shell.read(cx).store;
        let active = b.active_tab_id(&self.id, None);
        let split = active.as_deref().and_then(|id| b.split_of(id));
        let pages = split.map_or(1, |s| s.tab_ids.len().max(1));
        let current = if b.window_ui.get(&self.id).is_some_and(|ui| ui.panel.open) {
            pages
        } else if self.sidebar_focus.contains_focused(window, cx)
            || self.strip_focus.contains_focused(window, cx)
        {
            pages + 1
        } else {
            split
                .and_then(|s| s.tab_ids.iter().position(|id| Some(id) == active.as_ref()))
                .unwrap_or(0)
        };
        let next = bay_runtime::desktop_shortcuts::adjacent_region(current, pages, reverse);
        if crate::telemetry::sharing() && crate::feature_metrics::counted(b, &self.id) {
            crate::diagnostics::hit("focus_region_cycle");
        }
        self.sidebar.keyboard_row = None;
        if next == pages + 1 {
            let top = b.windows.get(&self.id).is_some_and(|w| {
                w.tab_layout.as_deref().or(b.settings.str("tabLayout")) == Some("top")
            });
            self.bar_was_open = false;
            self.shell.update(cx, |shell, cx| {
                shell.store.close_panel(&self.id);
                shell.changed(cx);
            });
            window.focus(
                if top {
                    &self.strip_focus
                } else {
                    &self.sidebar_focus
                },
                cx,
            );
            cx.notify();
        } else if next == pages {
            let url = active
                .as_ref()
                .and_then(|id| b.tabs.get(id))
                .map(|t| t.url.clone())
                .unwrap_or_default();
            self.shell.update(cx, |shell, cx| {
                shell.store.open_panel(&self.id, &url);
                shell.changed(cx);
            });
        } else {
            let target = split.and_then(|s| s.tab_ids.get(next)).cloned();
            self.shell.update(cx, |shell, cx| {
                shell.store.close_panel(&self.id);
                if let Some(id) = target.filter(|id| Some(id) != active.as_ref()) {
                    shell.store.activate(&id, Some(&self.id));
                }
                shell.changed(cx);
            });
            self.bar_was_open = false;
            self.focused_tab = self.shell.read(cx).store.active_tab_id(&self.id, None);
            window.focus(&self.focus_handle_for_page(cx), cx);
        }
    }

    /// Focus Sidebar: the keyboard goes to the tabs, down the side or across the top, which show if they're hidden.
    fn focus_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let b = &self.shell.read(cx).store;
        let top = b.windows.get(&self.id).is_some_and(|w| {
            w.tab_layout.as_deref().or(b.settings.str("tabLayout")) == Some("top")
        });
        if !top {
            return self.focus_sidebar(window, cx);
        }
        if crate::feature_metrics::counted(b, &self.id) {
            crate::diagnostics::hit("tab_strip_focus");
        }
        self.shell.update(cx, |shell, cx| {
            let b = &mut shell.store;
            if b.windows.get(&self.id).is_some_and(|w| !w.sidebar_open) {
                b.toggle_sidebar(&self.id);
            }
            b.close_panel(&self.id);
            shell.changed(cx);
        });
        // The command bar it may have closed doesn't hand the keyboard back to the page.
        self.bar_was_open = false;
        window.focus(&self.strip_focus, cx);
        cx.notify();
    }

    /// The shown page's keyboard focus, else the window's.
    pub fn focus_handle_for_page(&self, cx: &App) -> FocusHandle {
        let shell = self.shell.read(cx);
        let tab = shell.find_target(&self.id);
        tab.and_then(|id| match shell.live(id) {
            Some(live) => Some(live.native.focus_handle(cx)),
            None => self.pages.focus_handle(id),
        })
        .unwrap_or_else(|| self.focus.clone())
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
        let host: bay_parts::page::Host = self.host.clone();
        for (tab, page) in &shown {
            self.pages.open(&host, &self.id, tab, page, window, cx);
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

    /// This frame's look on its way to `theme`, where another page's color came into the window.
    fn fade_page_color(&mut self, theme: Rc<Theme>, cx: &App) -> Rc<Theme> {
        let space = self
            .shell
            .read(cx)
            .store
            .windows
            .get(&self.id)
            .map_or_else(String::new, |w| w.space_id.clone());
        // Between two spaces the pager blends their looks.
        let still = cx.reduce_motion() || self.motion.pager_offset().abs() > 0.001;
        self.motion
            .page_fade
            .frame(&space, theme, crate::motion::now(), still)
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
                .and_then(|i| b.window_spaces(&self.id).get(i))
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
}

impl Focusable for BrowserWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::onboarding::tour::begin_frame(&self.id, cx);
        let mut timing = self.layout_timing.begin();
        let _render = crate::diagnostics::span("render");
        self.activation_frame
            .set(crate::diagnostics::rendering(&self.id));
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
        let theme = self.fade_page_color(theme, cx);
        bay_widgets::theme_tooltips(&theme, window, cx);
        let (fonts, text) = {
            let b = &self.shell.read(cx).store;
            let fonts = bay_theme::window_fonts(b, Some(&self.id));
            (fonts, crate::plugins::mods::look(b, &self.id).text)
        };
        bay_widgets::fonts::follow(&fonts, window, cx);
        let library_host = crate::library_host::host(&self.shell);
        crate::boosts::follow(&library_host, &self.id, &theme, cx);
        crate::telemetry::glass_supported(window.liquid_glass_available());
        let see_through = bay_widgets::ui::see_through(&theme, window);
        if see_through != self.see_through {
            self.see_through = see_through;
            window.set_background_appearance(if see_through {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            });
        }
        self.tools = glass_state(&theme, window);
        let roles = theme.roles(Ground::Window);
        let placeholder = ink(roles.text_faint);
        if self.last_rename_style != Some((placeholder, text)) {
            self.last_rename_style = Some((placeholder, text));
            self.rename_field.update(cx, |field, cx| {
                field.style(placeholder.into(), TextRole::Body.size() + text.step(), cx)
            });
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
                .text_color(ink(roles.text))
                .key_context(crate::plugins::recovery::window_context(&self.id))
                .track_focus(&self.focus)
                .on_key_down(crate::platform::a11y::tab_navigation)
                .child(root)
                .when(self.command_bar.read(cx).visible(cx), |r| {
                    r.child(self.command_bar.clone())
                })
                .children(crate::toast::toast_layer(self, &theme, cx))
                .children(crate::cli::control_pill_layer(&theme, window, cx))
                .children(crate::tidy::preview::overlay(&self.id, cx))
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
        if current_library.is_none() {
            self.motion
                .library
                .preview(|| crate::library::preview_sidebar(&library_host, &self.id, window, cx));
        }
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
        // Keyboard-only reveal never writes the saved auto-hide preference.
        let w_sidebar_open = w.sidebar_open
            || self.sidebar_focus.contains_focused(window, cx)
            || self.strip_focus.contains_focused(window, cx);
        let sidebar_open = w_sidebar_open && !fullscreen_page && !tab_layout_top;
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
        // Docked while it's slid out over the page: the same sidebar goes to its place.
        let settling = self.motion.sidebar_settling.follow(
            dock_progress,
            dock.moving(now) && !tab_layout_top && !small && !fullscreen_page,
            sidebar_open && self.peek_out,
        );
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
            sidebar_open: w_sidebar_open,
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
        if settling.is_some() {
            self.peek_target = sidebar_open || self.pointer_in_peek;
        } else if !can_peek {
            self.peek_target = false;
            if sidebar_open {
                // It's docked: nothing is left over the page to slide away.
                self.motion.sidebar_peek = bay_runtime::sidebar_motion::Slide::new(0.);
            }
        }
        self.motion.sidebar_peek.set_target(
            if self.peek_target { 1. } else { 0. },
            now,
            cx.reduce_motion(),
        );
        let peek_progress = self.motion.sidebar_peek.value(now) as f32;
        sidebar::dev::record(|| {
            serde_json::json!({
                "at": now, "window": self.id,
                "viewport": [f32::from(viewport.width), f32::from(viewport.height)],
                "dock": dock_progress, "peek": peek_progress, "settling": settling,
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
        let settled = settling.unwrap_or(0.);
        let peek_frame = SidebarFrame::peek(peek_progress, sidebar_width).settling(settled);
        let peek_top = if caption_bar {
            caption.height
        } else {
            layout::CARD_TOP
        };
        let docked_top = if caption.sidebar_under_caption {
            caption.height
        } else {
            0.
        };
        let peek_top = peek_top + (docked_top - peek_top) * settled;
        let peeking = (can_peek || settling.is_some()) && self.peek_out;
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
                let top = if peeking {
                    layout::CARD_TOP * (1. - settled)
                } else {
                    0.
                };
                Some((
                    f64::from(((left + 25.) * 2.).round() / 2.),
                    f64::from(top + 27.),
                ))
            } else {
                None
            };
            crate::app::Lights {
                mode,
                center: center.map(|(x, y)| {
                    let scale = f64::from(window.interface_scale());
                    (x * scale, y * scale)
                }),
                opacity,
                color: {
                    let c = color(&theme.window_tint[0]);
                    [c.r, c.g, c.b, c.a]
                },
            }
        };
        let sidebar =
            (dock_mounted && !small && !tab_layout_top && settling.is_none()).then(|| {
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
        // New Tab starts its motions as it draws.
        if bay_widgets::motion::moving(&self.id, cx) {
            window.request_animation_frame();
        }
        let switcher = self.render_switcher(&theme, window, cx);
        // The hovered row's card, beside the sidebar or its peek. A panel or the tab switcher ends it.
        let hover_card = if extension_overlays.is_empty()
            && self.shell.read(cx).store.shown_peek(&self.id).is_none()
            && !self.panel_is_open(cx)
            && self.switcher.is_none()
            && window.is_window_active()
            && (sidebar_open
                || (can_peek && self.peek_out)
                || (strip.is_some() && !crate::tab_strip::drag::is_active(&self.id)))
        {
            let edge = if sidebar_open { 0. } else { PEEK_INSET };
            let left = if right {
                viewport_width - edge - sidebar_width
            } else {
                edge
            };
            self.render_hover_card(&theme, left, sidebar_width, right, window, cx)
        } else {
            // With what it was beside gone, it doesn't come back when that does.
            self.dismiss_hover(cx);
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
            .text_color(ink(roles.text))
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
                    this.dismiss_hover(cx);
                }
            }))
            .on_key_down(
                cx.listener(|this, event, window, cx| this.switcher_key(event, window, cx)),
            )
            .on_key_down(crate::platform::a11y::tab_navigation)
            .capture_any_mouse_up(cx.listener(|this, _, _, cx| this.switcher_mouse_up(cx)))
            .on_action(cx.listener(Self::undo_edit))
            .on_action(cx.listener(Self::commit_rename))
            .on_action(cx.listener(Self::cancel_rename))
            .child(WindowBackdrop::new(&theme, frame_on_glass(&theme, window)))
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
                            .top(px(docked_top))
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
                        d.top_0()
                            .left(px(STRIP_PEEK_LEFT))
                            .right_0()
                            .h(px(STRIP_PEEK_EDGE))
                    })
                    .when(!tab_layout_top, |d| {
                        d.top(px(layout::SIDEBAR_HEADER))
                            .bottom_0()
                            .w(px(PEEK_EDGE))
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
                // Over the page: glass or solid as the window's tools are, in the frame's own colors, with the edge and
                // shadow of what floats.
                // Going to its docked place, it comes down onto the frame it will be part of.
                let lifted = 1. - settled;
                let radius = px(corner::CARD * lifted);
                let edge = if roles.contrast {
                    px(1.)
                } else {
                    px(1. / window.scale_factor())
                };
                let rim = div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border(edge)
                    .border_color(ink(roles.panel_edge).opacity(lifted))
                    .pointer_events_none();
                let behind =
                    bay_parts::page::page_behind(&self.shell.read(cx).store, &self.id, &theme)
                        .unwrap_or(roles.ground[0]);
                let backdrop = WindowBackdrop::over_page(
                    &theme,
                    self.tools,
                    frame_on_glass(&theme, window),
                    behind,
                    corner::CARD * lifted,
                    lifted,
                );
                if tab_layout_top {
                    return root
                        .child(
                            div()
                                .id("strip-peek-away")
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(STRIP_PEEK_FOOT))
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
                                .occlude()
                                .left(px(PEEK_INSET))
                                .right(px(PEEK_INSET))
                                .top(px(STRIP_PEEK_TOP - (1. - peek_progress) * STRIP_PEEK_TRAVEL))
                                .h(px(STRIP_PEEK_HEIGHT))
                                .opacity(peek_progress)
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.pointer_in_peek = *hovered;
                                    if *hovered {
                                        this.show_peek(cx);
                                    } else {
                                        this.hide_peek(cx);
                                    }
                                }))
                                .child(backdrop.top())
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .top(px(STRIP_PEEK_PAD))
                                        .h(px(layout::TOP_STRIP_HEIGHT))
                                        .child(peek),
                                )
                                .child(rim),
                        );
                }
                root.when(settling.is_none(), |root| {
                    // The rest of the window hides it: the pointer reaching the page, or a click there.
                    root.child(
                        div()
                            .id("peek-away")
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .when(right, |d| d.left_0().right(px(PEEK_INSET + sidebar_width)))
                            .when(!right, |d| d.right_0().left(px(PEEK_INSET + sidebar_width)))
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
                })
                .child(
                    div()
                        .id("sidebar-peek")
                        .absolute()
                        .occlude()
                        .top(px(peek_top))
                        .bottom(px(layout::CARD_INSET * lifted))
                        .w(px(sidebar_width))
                        .when(right, |d| d.right(px(peek_frame.inset)))
                        .when(!right, |d| d.left(px(peek_frame.inset)))
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            this.pointer_in_peek = *hovered;
                            if *hovered {
                                this.show_peek(cx)
                            } else {
                                this.hide_peek(cx)
                            }
                        }))
                        .opacity(peek_frame.opacity)
                        .child(backdrop)
                        .child(div().size_full().overflow_hidden().child(peek))
                        .child(rim),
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
            .when(
                !small
                    && !fullscreen_page
                    && (tab_layout_top || library.open || (!sidebar_open && !peeking)),
                |root| root.children(sidebar::floating_warning(self, &theme, cx)),
            )
            .children(extension_overlays)
            .children(self.download_flight(viewport, shown_width, right, tab_layout_top, &theme))
            .child(self.downloads_panel.clone())
            .children(media_tabs)
            .children(sidebar::drag_motion::landing(self))
            .children(sidebar::easel_drop::for_image(
                self,
                &theme,
                sidebar_width,
                right,
                window,
                cx,
            ))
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
            .children(self.render_overview(&theme, window, cx))
            .children(live_icon)
            .children(crate::tidy::preview::overlay(&self.id, cx))
            .children(crate::onboarding::overlay(&self.id, cx))
            .children(crate::prompts::dialog_overlay(&self.id, cx))
            .children(design_samples(&theme, window, cx))
            .into_any_element()
    }
}

/// In a development build, the shared glass surfaces over the page (`bay://design`, Material).
fn design_samples(theme: &Theme, window: &mut Window, cx: &mut App) -> Option<gpui::AnyElement> {
    #[cfg(debug_assertions)]
    return bay_widgets::ui::gallery::floating(theme, window, cx);
    #[cfg(not(debug_assertions))]
    {
        let _ = (theme, window, cx);
        None
    }
}
