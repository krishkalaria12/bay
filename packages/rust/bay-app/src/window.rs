//! A browser window (apps/browser/src/App.tsx BrowserWindow): the backdrop, the sidebar, the page card holding the shown
//! tab's page, and the command bar over it. It draws from the shell's store and changes it through `app::update_store`.

use bay_theme::{LookInputs, Theme, theme_for, theme_key};
use bay_widgets::text_input::TextInput;
use bay_widgets::{GlassPanel, WindowBackdrop, color};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, Role, SharedString,
    Window, WindowAppearance, WindowBackgroundAppearance, actions, deferred, div, prelude::*, px,
};

use crate::app::{Shell, update_store};
use crate::sidebar;

actions!(bay_window, [CloseCommandBar, SubmitCommandBar]);

/// The window's metrics (apps/browser/src/lib/constants.ts layout).
pub mod layout {
    pub const SIDEBAR_WIDTH: f32 = 228.;
    pub const SIDEBAR_HEADER: f32 = 46.;
    pub const SIDEBAR_INSET: f32 = 6.;
    pub const ROW_HEIGHT: f32 = 36.;
    pub const ROW_GAP: f32 = 2.;
    pub const PINNED_HEIGHT: f32 = 41.;
    pub const CARD_TOP: f32 = 6.;
    pub const CARD_INSET: f32 = 7.;
    pub const CARD_RADIUS: f32 = 10.;
}

const BAR_WIDTH: f32 = 620.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseCommandBar, Some("CommandBar")),
        KeyBinding::new("enter", SubmitCommandBar, Some("CommandBar")),
    ]);
}

pub struct BrowserWindow {
    pub shell: Entity<Shell>,
    pub id: String,
    bar: Entity<TextInput>,
    focus: FocusHandle,
    /// The command bar session the field was last opened for.
    bar_session: Option<String>,
    /// The tab whose page last had the keyboard.
    focused_tab: Option<String>,
    /// Whether the window's background is see-through now (a glass theme's material needs it).
    see_through: bool,
    pub scroll: gpui::ScrollHandle,
}

impl BrowserWindow {
    pub fn new(
        shell: Entity<Shell>,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&shell, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        Self {
            shell,
            id,
            bar: cx.new(|cx| TextInput::new("Search or enter address", cx)),
            focus: cx.focus_handle(),
            bar_session: None,
            focused_tab: None,
            see_through: false,
            scroll: gpui::ScrollHandle::new(),
        }
    }

    /// The keyboard follows the store: an opened command bar takes it, and a tab switched to gives it to its page (as in
    /// Chrome, so Space reaches the page rather than the row that was clicked).
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.read(cx);
        let panel = shell
            .store
            .window_ui
            .get(&self.id)
            .map(|ui| ui.panel.clone())
            .unwrap_or_default();
        let active = shell.store.active_tab_id(&self.id, None);
        let page = active
            .as_ref()
            .and_then(|id| shell.live(id))
            .map(|live| live.native.clone());
        if panel.open {
            if self.bar_session != panel.session_id {
                self.bar_session.clone_from(&panel.session_id);
                let text = panel.initial_text.clone();
                self.bar.update(cx, |bar, cx| bar.set_text(text, cx));
                window.focus(&self.bar.focus_handle(cx), cx);
            }
            return;
        }
        let bar_was_open = self.bar_session.take().is_some();
        if bar_was_open || self.focused_tab != active {
            self.focused_tab.clone_from(&active);
            match page {
                Some(page) => window.focus(&page.focus_handle(cx), cx),
                None if bar_was_open => window.focus(&self.focus, cx),
                None => {}
            }
        }
    }

    fn theme(&self, window: &Window, cx: &App) -> Theme {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let look = LookInputs {
            app_dark: dark,
            ..Default::default()
        };
        theme_for(&theme_key(
            &self.shell.read(cx).store,
            Some(&self.id),
            None,
            &look,
        ))
    }

    fn close_bar(&mut self, _: &CloseCommandBar, _: &mut Window, cx: &mut Context<Self>) {
        let id = self.id.clone();
        update_store(&self.shell, cx, |b| b.close_panel(&id));
    }

    fn submit_bar(&mut self, _: &SubmitCommandBar, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.bar.read(cx).text().trim().to_owned();
        self.bar.update(cx, |bar, cx| bar.reset(window, cx));
        let id = self.id.clone();
        update_store(&self.shell, cx, |b| {
            let mode = b.window_ui.get(&id).and_then(|ui| ui.panel.mode.clone());
            if typed.is_empty() {
                return b.close_panel(&id);
            }
            if mode.as_deref() == Some("newTab") {
                b.submit_new_tab_panel(&id, &typed);
                return;
            }
            b.close_panel(&id);
            match b.active_tab_id(&id, None) {
                Some(tab) => b.navigate(&tab, &typed, true),
                None => {
                    b.new_tab(
                        &id,
                        bay_state::store::NewTab {
                            url: Some(typed),
                            ..Default::default()
                        },
                    );
                }
            }
        });
    }

    fn render_card(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = self.shell.read(cx);
        let active = shell.store.active_tab_id(&self.id, None);
        let page = active
            .as_ref()
            .and_then(|id| shell.live(id))
            .map(|live| live.native.clone());
        div()
            .id("card")
            .size_full()
            .rounded(px(layout::CARD_RADIUS))
            .overflow_hidden()
            .bg(color(&theme.card))
            .role(Role::Group)
            .aria_label("Page")
            .when_some(page, |card, page| card.child(page))
    }

    fn render_bar(
        &self,
        window: &Window,
        theme: &Theme,
        sidebar_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let width = window.viewport_size().width;
        let left = (width - px(BAR_WIDTH) + px(sidebar_width)) / 2.;
        let bar = self.bar.read(cx);
        let hint = if bar.is_composing() {
            SharedString::from("Composing…")
        } else if bar.text().trim().is_empty() {
            SharedString::from("Type a search or an address")
        } else {
            SharedString::from(format!("Enter opens {}", bar.text().trim()))
        };
        deferred(
            div()
                .id("command-bar")
                .absolute()
                .top(px(96.))
                .left(left)
                .w(px(BAR_WIDTH))
                .key_context("CommandBar")
                .on_action(cx.listener(Self::close_bar))
                .on_action(cx.listener(Self::submit_bar))
                .occlude()
                .role(Role::Dialog)
                .aria_label("Command bar")
                .child(
                    GlassPanel::new(theme).radius(14.).child(
                        div()
                            .p(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .text_color(color(&theme.text_primary))
                            .child(self.bar.clone())
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(color(&theme.text_secondary))
                                    .child(hint),
                            ),
                    ),
                ),
        )
        .with_priority(1)
    }
}

impl Focusable for BrowserWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme(window, cx);
        if theme.glass != self.see_through {
            self.see_through = theme.glass;
            window.set_background_appearance(if theme.glass {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            });
        }
        let shell = self.shell.read(cx);
        let Some(w) = shell.store.windows.get(&self.id) else {
            return div().size_full().into_any_element();
        };
        let fullscreen_page = shell
            .store
            .active_tab_id(&self.id, None)
            .is_some_and(|id| shell.pages_fullscreen(&id));
        let right = shell.store.settings.str("sidebarPosition") == Some("right");
        let sidebar_open = w.sidebar_open && !fullscreen_page;
        let panel_open = shell
            .store
            .window_ui
            .get(&self.id)
            .is_some_and(|ui| ui.panel.open);
        let sidebar_width = shell
            .store
            .settings
            .value("sidebarWidth")
            .and_then(|v| v.as_f64())
            .map_or(layout::SIDEBAR_WIDTH, |v| v as f32);
        let slot = if sidebar_open {
            sidebar_width
        } else {
            layout::CARD_INSET
        };
        let sidebar =
            sidebar_open.then(|| sidebar::render(self, &theme, sidebar_width, window, cx));
        let card = self.render_card(&theme, cx);
        let content = div()
            .flex_1()
            .h_full()
            .when(!fullscreen_page, |c| {
                c.pt(px(layout::CARD_TOP))
                    .pb(px(layout::CARD_INSET))
                    .when(right, |c| c.pl(px(layout::CARD_INSET)))
                    .when(!right, |c| c.pr(px(layout::CARD_INSET)))
            })
            .child(card);
        let shown_width = if sidebar_open { sidebar_width } else { 0. };
        div()
            .relative()
            .size_full()
            .flex()
            .when(right, |root| root.flex_row_reverse())
            .when(!right, |root| root.flex_row())
            .text_color(color(&theme.text_primary))
            .child(WindowBackdrop::new(&theme))
            .track_focus(&self.focus)
            .child(div().h_full().w(px(slot)).flex_none().children(sidebar))
            .child(content)
            // No sidebar to move the window by: the gap over the page does.
            .when(!sidebar_open && !fullscreen_page, |root| {
                root.child(
                    div()
                        .id("drag-top")
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(layout::CARD_TOP))
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            window.start_window_move()
                        }),
                )
            })
            .when(panel_open, |root| {
                root.child(self.render_bar(window, &theme, shown_width, cx))
            })
            .into_any_element()
    }
}
