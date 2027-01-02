//! The ⌃⇥ tab switcher: its steps, the keyboard and pointer while it's open, and its panel.

use bay_runtime::site::address::own_page;
use bay_runtime::tab_switcher::RecentTabs;
use bay_theme::Theme;
use bay_theme::design::{Roles, corner, space};
use bay_widgets::ui::{
    ListRow, Surface, SurfaceRole, panel_heading, surface_look, surface_presence,
};
use gpui::{
    AccessibleAction, AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent,
    ModifiersChangedEvent, MouseMoveEvent, Pixels, Role, ScrollHandle, SharedString, Window,
    deferred, div, prelude::*, px,
};

use super::BrowserWindow;
use crate::app::{Inbound, Shell, update_store};
use crate::platform::services::{self, Event, Verb};
use crate::sidebar;

const WIDTH: f32 = 400.;
const ICON: f32 = 18.;
/// How long ⌃ is held before the panel shows: a quick ⌃⇥ only switches.
const WAIT: std::time::Duration = std::time::Duration::from_millis(140);

/// The switcher while ⌃ is held.
pub(super) struct TabSwitcher {
    tabs: RecentTabs,
    /// Whether the wait is over.
    visible: bool,
    /// The keyboard's place while the panel shows, so a screen reader follows the choice.
    list: FocusHandle,
    /// What had the keyboard before.
    before: Option<FocusHandle>,
}

impl TabSwitcher {
    #[cfg(feature = "harness")]
    pub(super) fn dev_state(&self) -> serde_json::Value {
        serde_json::json!({
            "ids": self.tabs.ids(), "index": self.tabs.index(), "visible": self.visible,
        })
    }
}

/// What the panel shows. It stays while the panel fades out.
pub(super) struct Panel {
    /// Which opening it is: each has its own glass.
    opening: u64,
    /// Store revision when `rows` were built.
    rev: u64,
    /// Appearance when `rows` were built (affects bundled icons).
    dark: bool,
    rows: Vec<RecentRow>,
    chosen: String,
    scroll: ScrollHandle,
}

struct RecentRow {
    id: String,
    title: String,
    /// Empty for Bay's own pages and a tab with no page yet.
    address: String,
    url: String,
    custom_icon: Option<String>,
    image: Option<crate::engine::Favicon>,
}

impl RecentRow {
    fn new(shell: &Entity<Shell>, id: &str, dark: bool, cx: &mut App) -> Option<Self> {
        let tab = shell.read(cx).store.tabs.get(id)?.clone();
        let own = own_page(&tab.url).map(|page| page.name);
        let title = own
            .filter(|_| tab.custom_title.as_ref().is_none_or(String::is_empty))
            .map_or_else(|| sidebar::tab_title(&tab), str::to_owned);
        let address = match own {
            Some(_) => String::new(),
            None => bay_core::input::suggest::display_url(&tab.url),
        };
        let icon = tab.favicon.as_deref();
        let image = sidebar::rows::page_icon(shell, &tab.space_id, &tab.url, icon, dark, cx);
        Some(Self {
            id: tab.id,
            title,
            address,
            url: tab.url,
            custom_icon: tab.custom_icon,
            image,
        })
    }

    fn draw(
        &self,
        index: usize,
        chosen: bool,
        roles: &Roles,
        cx: &mut Context<BrowserWindow>,
    ) -> impl IntoElement + use<> {
        let icon = crate::command_bar::tab_icon(
            self.custom_icon.as_deref(),
            self.image.clone(),
            &self.url,
            ICON,
            roles,
        );
        let view = cx.entity().downgrade();
        let (moved, pressed, asked) = (self.id.clone(), self.id.clone(), self.id.clone());
        let mut row = ListRow::new(("switcher", index), self.title.clone(), roles)
            .role(Role::ListBoxOption)
            .current(false)
            .selected(chosen)
            .lead(icon)
            .dress(move |row| {
                // The box round it hears the pointer: a still one would light a row that isn't the choice.
                row.pointer_events_none()
                    .h(px(ListRow::TALL))
                    .rounded(px(corner::nested(corner::PALETTE, space::SMALL)))
                    .when(chosen, |row| row.aria_active_descendant())
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.choose_recent(&asked, window, cx));
                    })
            });
        if !self.address.is_empty() {
            row = row
                .name(format!("{}, {}", self.title, self.address))
                .under(self.address.clone());
        }
        div()
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let at = (event.position.x.as_f32(), event.position.y.as_f32());
                if let Some(switcher) = this.switcher.as_mut()
                    && switcher.tabs.pointer_moved(at)
                    && switcher.tabs.pick(&moved)
                {
                    cx.notify();
                }
            }))
            // On a Mac a click with ⌃ held is a right click.
            .on_any_mouse_down(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.choose_recent(&pressed, window, cx);
            }))
            .child(row)
    }
}

pub(crate) fn start_switcher_capture(shell: &Entity<Shell>, cx: &App) {
    let queue = shell.read(cx).queue();
    services::subscribe(Event::SwitcherInput, move |value| {
        if let Some(input) = value.as_str() {
            let _ = queue.unbounded_send(Inbound::Switcher(input.to_owned()));
        }
    });
}

pub(super) fn capture(enabled: bool) {
    services::call(
        Verb::SwitcherCapture,
        &serde_json::json!({"enabled": enabled}),
        |_| {},
    );
}

pub(crate) fn switcher_input(shell: &Entity<Shell>, input: &str, cx: &mut App) {
    each_view(shell, cx, |view, window, cx| match input {
        "commit" => view.commit_switcher(window, cx),
        "cancel" => view.cancel_switcher(window, cx),
        "next" if view.switcher.is_some() => view.step_switcher(false, window, cx),
        "previous" if view.switcher.is_some() => view.step_switcher(true, window, cx),
        _ => {}
    });
}

/// Leaving the app commits the tab already chosen, as releasing Control does.
pub(crate) fn app_resigned(shell: &Entity<Shell>, cx: &mut App) {
    end_switchers(shell, true, cx);
}

fn end_switchers(shell: &Entity<Shell>, commit: bool, cx: &mut App) {
    each_view(shell, cx, |view, window, cx| {
        if commit {
            view.commit_switcher(window, cx);
        } else {
            view.cancel_switcher(window, cx);
        }
    });
}

/// Runs `f` on every open window's view.
fn each_view(
    shell: &Entity<Shell>,
    cx: &mut App,
    f: impl Fn(&mut BrowserWindow, &mut Window, &mut Context<BrowserWindow>),
) {
    let windows: Vec<_> = {
        let shell = shell.read(cx);
        shell
            .store
            .windows
            .keys()
            .filter_map(|id| shell.window_view(id, cx))
            .collect()
    };
    for (handle, view) in windows {
        let _ = cx.update_window(handle, |_, window, cx| {
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| f(view, window, cx));
            }
        });
    }
}

impl BrowserWindow {
    /// ⌃⇥ (spaceSwitcher.ts switcherStep): the first press picks the previous tab and shows the list a moment later;
    /// each next moves along it. Letting go of ⌃ switches.
    pub(super) fn step_switcher(
        &mut self,
        backward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(switcher) = self.switcher.as_mut() {
            switcher.tabs.step(backward);
            return cx.notify();
        }
        let ids = self.shell.read(cx).store.recent_tab_ids(&self.id);
        let Some(tabs) = RecentTabs::new(ids, backward) else {
            return;
        };
        self.switcher = Some(TabSwitcher {
            tabs,
            visible: false,
            list: cx.focus_handle(),
            before: window.focused(cx),
        });
        window.focus(&self.focus, cx);
        capture(true);
        self.switcher_generation += 1;
        let generation = self.switcher_generation;
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(WAIT).await;
            let _ = view.update_in(cx, |this, window, cx| {
                if this.switcher_generation == generation
                    && let Some(switcher) = this.switcher.as_mut()
                {
                    switcher.visible = true;
                    window.focus(&switcher.list, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The store changed: a tab that closed leaves the list, and one tab alone ends it.
    pub(super) fn follow_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let b = &self.shell.read(cx).store;
        let Some(switcher) = self.switcher.as_mut() else {
            return;
        };
        if !switcher.tabs.retain(|id| b.tabs.contains_key(id)) {
            return;
        }
        // The keyboard may have been in the page that closed.
        switcher.before = None;
        if switcher.tabs.ids().len() < 2 {
            return self.cancel_switcher(window, cx);
        }
        // The page that comes to the front takes the keyboard, so the switcher takes it back.
        cx.defer_in(window, |this, window, cx| {
            if let Some(switcher) = &this.switcher {
                let focus = if switcher.visible {
                    &switcher.list
                } else {
                    &this.focus
                };
                window.focus(focus, cx);
            }
        });
    }

    /// Takes what the panel shows from the switcher and the store, rebuilding rows only when
    /// the opening, store revision, or appearance changed.
    fn fill_switcher(&mut self, dark: bool, cx: &mut Context<Self>) {
        let Some(switcher) = &self.switcher else {
            return;
        };
        let rev = self.shell.read(cx).revision();
        let opening = self.switcher_generation;
        let chosen = switcher.tabs.chosen();
        let index = switcher.tabs.index();
        if let Some(panel) = self.switcher_panel.as_mut()
            && panel.opening == opening
            && panel.rev == rev
            && panel.dark == dark
        {
            if panel.chosen != chosen {
                chosen.clone_into(&mut panel.chosen);
                panel.scroll.scroll_to_item(index);
            }
            return;
        }
        let chosen = chosen.to_owned();
        let rows = switcher
            .tabs
            .ids()
            .iter()
            .filter_map(|id| RecentRow::new(&self.shell, id, dark, cx))
            .collect();
        let last = self
            .switcher_panel
            .take()
            .filter(|panel| panel.opening == opening);
        let scroll = last
            .as_ref()
            .map(|panel| panel.scroll.clone())
            .unwrap_or_default();
        if last.is_none_or(|panel| panel.chosen != chosen) {
            scroll.scroll_to_item(index);
        }
        self.switcher_panel = Some(Panel {
            opening,
            rev,
            dark,
            rows,
            chosen,
            scroll,
        });
    }

    pub(super) fn render_switcher(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let list = self
            .switcher
            .as_ref()
            .filter(|switcher| switcher.visible)
            .map(|switcher| switcher.list.clone());
        let open = list.is_some();
        let role = SurfaceRole::Palette;
        let key = SharedString::from(format!("switcher-shown:{}", self.id));
        let Some(shown) = surface_presence(key, role, open, window, cx) else {
            self.switcher_panel = None;
            return None;
        };
        if open {
            self.fill_switcher(theme.dark, cx);
        }
        let panel = self.switcher_panel.as_ref()?;
        let look = surface_look(role, theme, window);
        let r = look.roles;
        let viewport = window.viewport_size();
        let room = |side: Pixels| (f32::from(side) - 2. * space::BLOCK).max(0.);
        let rows: Vec<_> = panel
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| row.draw(index, row.id == panel.chosen, &r, cx))
            .collect();
        let content = div()
            .max_h(px(room(viewport.height)))
            .p(px(space::SMALL))
            .flex()
            .flex_col()
            .child(panel_heading(&r, "Recent Tabs", None))
            .child(
                div()
                    .id("switcher-rows")
                    .role(Role::ListBox)
                    .aria_label("Recent Tabs")
                    .when_some(list, |d, list| d.track_focus(&list))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&panel.scroll)
                    .children(rows),
            );
        let id = SharedString::from(format!("switcher-surface:{}", panel.opening));
        let mut surface = Surface::new(id, &look).shown(shown).child(content);
        let behind = bay_parts::page::page_behind(&self.shell.read(cx).store, &self.id, theme);
        if let Some(behind) = behind {
            surface = surface.behind(behind);
        }
        let layer = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .when(!open, |d| d.pointer_events_none())
            .child(div().w(px(WIDTH.min(room(viewport.width)))).child(surface));
        Some(deferred(layer).with_priority(3).into_any_element())
    }

    pub(super) fn cancel_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(switcher) = self.switcher.take() else {
            return;
        };
        capture(false);
        let focus = switcher
            .before
            .unwrap_or_else(|| self.focus_handle_for_page(cx));
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn commit_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(switcher) = self.switcher.take() else {
            return;
        };
        capture(false);
        let tab = switcher.tabs.chosen();
        // A click chooses and switches before the panel is drawn again.
        if switcher.visible
            && let Some(panel) = self.switcher_panel.as_mut()
        {
            tab.clone_into(&mut panel.chosen);
        }
        let shell = self.shell.clone();
        let unchanged = shell.read(cx).store.active_tab_id_ref(&self.id, None) == Some(tab);
        update_store(&shell, cx, |b| b.activate(tab, Some(&self.id)));
        let focus = switcher
            .before
            .filter(|_| unchanged)
            .unwrap_or_else(|| self.focus_handle_for_page(cx));
        window.focus(&focus, cx);
        cx.notify();
    }

    fn choose_recent(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(switcher) = self.switcher.as_mut() {
            switcher.tabs.pick(id);
            self.commit_switcher(window, cx);
        }
    }

    pub(super) fn switcher_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switcher.is_none() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_switcher(window, cx),
            "enter" => self.commit_switcher(window, cx),
            "left" | "up" => self.step_switcher(true, window, cx),
            "right" | "down" => self.step_switcher(false, window, cx),
            "tab" if event.keystroke.modifiers.control => {
                self.step_switcher(event.keystroke.modifiers.shift, window, cx)
            }
            _ => {}
        }
        cx.stop_propagation();
    }

    pub(super) fn switcher_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switcher.is_some() && !event.modifiers.control {
            self.commit_switcher(window, cx);
        }
    }

    pub(super) fn switcher_mouse_up(&mut self, cx: &mut Context<Self>) {
        // ShellModule's capture applies to mouse-up in any of the app's windows.
        let shell = self.shell.clone();
        cx.defer(move |cx| end_switchers(&shell, false, cx));
    }
}
