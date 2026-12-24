//! Little Bay in the app (components/littleBay/service.ts, LittleBayWindow.tsx): the shortcut and menu bar button
//! follow Settings › Links, the Little Bays left alone are put away, and its window's bar.

use std::cell::Cell;
use std::collections::HashMap;

use crate::platform::desktop::{self as engine, HotKeyStatus};
use bay_state::store::Browser;
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color, space_glyph};
use gpui::{
    AnyElement, App, Context, MouseButton, Role, SharedString, Window, div, img, prelude::*, px,
};
use serde_json::Value;

use crate::app::{Shell, update_store};
use crate::sidebar::KeyboardControl;
use crate::window::BrowserWindow;

thread_local! {
    /// Whether another app holds the chosen shortcut (Settings › Links says so).
    static TAKEN: Cell<bool> = const { Cell::new(false) };
}

/// Whether the Little Bay shortcut chosen is held by another app or by macOS.
pub fn shortcut_taken() -> bool {
    TAKEN.get()
}

/// How often the Little Bays left alone are looked for (PUT_AWAY_SWEEP_MS): their time is hours.
const SWEEP_EVERY_MS: f64 = 60_000.;

/// What the app keeps for Little Bay: the shortcut and button as registered, and when each Little Bay was last used.
#[derive(Default)]
pub struct LittleBay {
    /// The shortcut registered, as saved (none: never applied yet, or none chosen).
    shortcut: Option<Option<Value>>,
    menu_bar: Option<bool>,
    used_at: HashMap<String, f64>,
    front: Option<String>,
    inactive: bool,
    next_sweep: f64,
}

impl LittleBay {
    pub fn next_due(&self, b: &Browser) -> Option<f64> {
        bay_runtime::little_bay::put_away_needed(b).then_some(self.next_sweep)
    }

    /// Registers the shortcut and shows the button when Settings › Links changes them (service.ts apply), and notes
    /// the window that came forward.
    pub fn follow(&mut self, b: &Browser) {
        let shortcut = b
            .settings
            .value("littleBayShortcut")
            .filter(|v| v.is_object())
            .cloned();
        if self.shortcut.as_ref() != Some(&shortcut) {
            let modifiers: Vec<String> = shortcut
                .as_ref()
                .and_then(|s| s.get("modifiers"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| m.as_str().map(str::to_owned))
                .collect();
            let code = shortcut
                .as_ref()
                .and_then(|s| s.get("keyCode"))
                .and_then(Value::as_u64)
                .and_then(|c| u16::try_from(c).ok());
            let status = engine::set_little_bay_hot_key(code.map(|c| (c, modifiers.as_slice())));
            TAKEN.set(status == HotKeyStatus::Taken);
            self.shortcut = Some(shortcut);
        }
        let menu_bar = b
            .settings
            .value("littleBayMenuBarItem")
            .and_then(Value::as_bool)
            == Some(true);
        if self.menu_bar != Some(menu_bar) {
            engine::set_little_bay_menu_bar(menu_bar);
            self.menu_bar = Some(menu_bar);
        }
        let front = b.ui.focused_window_id.clone();
        if front != self.front {
            let now = b.now();
            // A window stops being in use when another comes forward.
            if let Some(old) = self.front.take() {
                self.used_at.insert(old, now);
            }
            if let Some(new) = &front {
                self.used_at.insert(new.clone(), now);
                self.inactive = false;
            }
            self.front = front;
        }
        self.used_at.retain(|id, _| b.windows.contains_key(id));
    }

    /// Bay came to the front or went to the background: the window in front stops being in use.
    pub fn set_active(&mut self, active: bool, now: f64) {
        if !active && let Some(front) = &self.front {
            self.used_at.insert(front.clone(), now);
        }
        self.inactive = !active;
    }

    /// Closes the Little Bays left alone for their time (their pages go to the archive). Whether any closed.
    pub fn put_away(&mut self, b: &mut Browser) -> bool {
        let now = b.now();
        if now < self.next_sweep || !bay_runtime::little_bay::put_away_needed(b) {
            return false;
        }
        self.next_sweep = now + SWEEP_EVERY_MS;
        let in_use = (!self.inactive)
            .then(|| b.ui.focused_window_id.clone())
            .flatten();
        let ids = bay_runtime::little_bay::to_put_away(
            b,
            now,
            |id| self.used_at.get(id).copied(),
            in_use.as_deref(),
        );
        for id in &ids {
            self.used_at.remove(id);
            b.close_window(id);
        }
        !ids.is_empty()
    }
}

// MARK: The window's bar

/// The bar's height over the one page card, and the inset around it (constants.ts).
pub use bay_widgets::layout::LITTLE_BAY_BAR_HEIGHT as BAR_HEIGHT;
pub const INSET: f32 = 6.;
/// Where the window's buttons sit, centred in the bar.
pub const LIGHTS_CENTER: (f64, f64) = (20., 19.);
const FIELD_LEFT: f32 = 84.;
const FIELD_HEIGHT: f32 = 28.;
const BUTTON: f32 = 28.;

thread_local! {
    /// The windows whose Copy Link was just pressed: it shows a checkmark for a moment.
    static COPIED: std::cell::RefCell<HashMap<String, std::time::Instant>> = Default::default();
    static PROGRESS: std::cell::RefCell<HashMap<String, bay_runtime::little_bay::Progress>> = Default::default();
}

pub fn moving(window: &str) -> bool {
    PROGRESS.with_borrow(|runs| {
        runs.get(window)
            .is_some_and(|run| run.moving(crate::motion::now()))
    })
}

fn space_menu(shell: &gpui::Entity<Shell>, window: &str, cx: &mut App) {
    let b = &shell.read(cx).store;
    let Some(tab) = b
        .active_tab_id_ref(window, None)
        .and_then(|id| b.tabs.get(id))
    else {
        return;
    };
    let rows = |open: bool| {
        b.space_order
            .iter()
            .filter_map(|id| b.spaces.get(id))
            .map(|space| space_row(space, space.id == tab.space_id, open))
            .collect::<Vec<_>>()
    };
    let mut items = rows(false);
    if !tab.url.is_empty() {
        items.push(MenuItem::separator());
        items.push(
            MenuItem::submenu("Open in Bay", rows(true))
                .symbol("arrow.up.left.and.arrow.down.right"),
        );
    }
    let tab_id = tab.id.clone();
    crate::sidebar::menus::open_popup(
        shell,
        window,
        items,
        cx,
        move |shell, window, choice, cx| {
            let Some((action, space)) = choice.split_once(':') else {
                return;
            };
            choose_space(shell, window, tab_id, space, action == "open", cx);
        },
    );
}

/// A Space in the picker and in Open in Bay: its emoji, else its colour (a symbol icon keeps the dot).
fn space_row(space: &bay_state::model::Space, current: bool, open: bool) -> MenuItem {
    let swatch = space
        .theme
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|theme| theme.colors.first())
        .map_or(bay_theme::space_color(&space.color).swatch, String::as_str);
    let action = if open { "open" } else { "switch" };
    let item = MenuItem::action(format!("{action}:{}", space.id), &space.name)
        .swatch(swatch)
        .checked(current && !open)
        .enabled(open || !current);
    let emoji = space.icon.as_deref().filter(|icon| {
        !icon.is_empty() && !icon.starts_with(bay_runtime::space_icons::SYMBOL_PREFIX)
    });
    match emoji {
        Some(emoji) => item.emoji(emoji),
        None => item,
    }
}

fn choose_space(
    shell: &gpui::Entity<Shell>,
    window: &str,
    tab_id: String,
    space: &str,
    open: bool,
    cx: &mut App,
) {
    let b = &shell.read(cx).store;
    let Some(destination) = b.spaces.get(space) else {
        return;
    };
    if b.active_tab_id_ref(window, None) != Some(&tab_id) {
        return;
    }
    let tab = &b.tabs[&tab_id];
    let reload =
        !tab.url.is_empty() && b.engine_profile_ref(&tab.space_id) != b.engine_profile_ref(space);
    let (window, space, from) = (window.to_owned(), space.to_owned(), tab.space_id.clone());
    let apply = move |b: &mut Browser| {
        // A confirmation can outlive the tab or the Space it was shown for.
        if b.active_tab_id_ref(&window, None) != Some(&tab_id) || b.tabs[&tab_id].space_id != from {
            return;
        }
        if from != space {
            if !b.switch_little_bay_space(&window, &space) {
                return;
            }
            crate::feature_metrics::space_switched("little_bay");
        }
        if open {
            bay_runtime::little_bay::open_in_main_window(b, &window);
        }
    };
    if reload && crate::prompts::warn_before_space_move(b) {
        let (verb, action) = if open {
            ("Open", "Open in Bay")
        } else {
            ("Reload", "Switch Space")
        };
        let name = bay_runtime::extensions::middle_ellipsis(&destination.name, 48);
        let options = crate::prompts::ConfirmOptions::new(
            &format!("{verb} in {name}?"),
            "The page will reload with this space’s sign-ins and site data. Unsaved changes may be lost.",
            action,
        ).within(&tab.window_id);
        crate::prompts::when_confirmed(options, cx, move |cx| {
            crate::prompts::change_store(cx, apply)
        });
    } else {
        update_store(shell, cx, apply);
    }
}

fn space_picker(view: &BrowserWindow, theme: &Theme, wide: bool, cx: &App) -> Option<AnyElement> {
    let b = &view.shell.read(cx).store;
    if b.space_order.len() < 2 {
        return None;
    }
    let space = b.spaces.get(&b.windows.get(&view.id)?.space_id)?;
    let label = format!("Switch Space ({})", space.name);
    let shell = view.shell.clone();
    let id = view.id.clone();
    let bar = view.command_bar.clone();
    Some(
        div()
            // A stationary pointer must not keep the previous Space’s tooltip.
            .id(SharedString::from(format!("little-bay-space:{}", space.id)))
            .role(Role::Button)
            .aria_label(SharedString::from(label.clone()))
            .keyboard_control(theme.dark)
            .tooltip(bay_widgets::tooltip(label))
            .h(px(BUTTON))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(7.))
            .rounded(px(8.))
            .bg(color(&theme.toolbar_hover))
            .hover(|d| d.bg(color(&theme.toolbar_pressed)))
            .active(|d| d.opacity(0.75))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                if let Some(input) = bar.read(cx).input_focus_if_open(cx) {
                    window.focus(&input, cx);
                }
                space_menu(&shell, &id, cx);
            })
            .child(space_glyph(space.icon.as_deref(), &space.name, 15., theme))
            .when(wide, |d| {
                d.child(
                    div()
                        .max_w(px(96.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(space.name.clone())),
                )
            })
            .child(
                Icon::new("chevron.down")
                    .size(9.)
                    .weight(600)
                    .color(color(&theme.text_secondary)),
            )
            .into_any_element(),
    )
}

/// Little Bay's bar (LittleBayBar): the window's buttons, the page's favicon, host and title (a click opens the field
/// on its address), Copy Link, the Space picker and Open in Bay. The remaining bar drags the window.
pub fn bar(
    view: &BrowserWindow,
    theme: &Theme,
    width: f32,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let shell = view.shell.clone();
    let id = view.id.clone();
    let (tab, live, profile, panel_open) = {
        let b = &shell.read(cx).store;
        let tab = b
            .active_tab_id(&id, None)
            .and_then(|t| b.tabs.get(&t))
            .cloned();
        let live = tab.as_ref().and_then(|t| b.live.get(&t.id)).cloned();
        let profile = tab.as_ref().map(|t| b.engine_profile(&t.space_id));
        let panel_open = b.window_ui.get(&id).is_some_and(|ui| ui.panel.open);
        (tab, live, profile, panel_open)
    };
    let url = tab.as_ref().map(|t| t.url.clone()).unwrap_or_default();
    let copied = COPIED.with_borrow(|c| {
        c.get(&id)
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(1400))
    });
    let insecure = tab.as_ref().is_some_and(|tab| {
        bay_runtime::site::controls::insecure_warning(
            crate::site::tab(&tab.id, cx).security.as_ref(),
        )
        .is_some()
    });
    let icon: AnyElement = if insecure {
        Icon::new("lock.open.trianglebadge.exclamationmark.fill")
            .size(12.)
            .color(color(&theme.text_secondary))
            .into_any_element()
    } else if url.is_empty() {
        Icon::new("magnifyingglass")
            .size(12.)
            .color(color(&theme.placeholder))
            .into_any_element()
    } else {
        let favicon = profile
            .and_then(|profile| {
                shell.update(cx, |shell, _| {
                    shell.engine.favicon(
                        &profile,
                        &url,
                        tab.as_ref().and_then(|t| t.favicon.as_deref()),
                    )
                })
            })
            .or_else(|| crate::engine::bundled::site_icon(&url, theme.dark));
        match favicon {
            Some(image) => img(image).size(px(16.)).rounded(px(3.)).into_any_element(),
            None => crate::sidebar::tab_icon::fallback(&url, 16., theme),
        }
    };
    let host = bay_runtime::little_bay::page_host(&url);
    let title = tab
        .as_ref()
        .map(|t| t.custom_title.clone().unwrap_or_else(|| t.title.clone()))
        .unwrap_or_default();
    let label: AnyElement = if url.is_empty() {
        div()
            .flex_1()
            .truncate()
            .text_size(px(13.))
            .text_color(color(&theme.placeholder))
            .child("Search or enter address")
            .into_any_element()
    } else {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .max_w(gpui::relative(0.6))
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(host.clone())),
            )
            .when(!title.is_empty() && title != host, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .text_color(color(&theme.text_secondary))
                        .h(px(18.))
                        .pl(px(2.))
                        .child(crate::site::fade_text_over(format!("  {title}"), 14.)),
                )
            })
            .into_any_element()
    };
    let loading = live.as_ref().filter(|l| l.is_loading).map(|l| {
        PROGRESS.with_borrow_mut(|runs| {
            let run = runs
                .entry(id.clone())
                .or_insert_with(|| bay_runtime::little_bay::Progress::new(l.progress));
            let now = crate::motion::now();
            run.retarget(l.progress, now, cx.reduce_motion());
            let progress = run.value(now);
            crate::sidebar::dev::record(|| serde_json::json!({"kind":"little", "at":now, "window":id, "progress":progress, "reduced":cx.reduce_motion()}));
            progress
        })
    });
    if loading.is_none() {
        PROGRESS.with_borrow_mut(|runs| runs.remove(&id));
    }
    let field = div()
        .id("little-bay-field")
        .relative()
        .size_full()
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .role(Role::Button)
        .aria_label("Search or enter address")
        .when(panel_open, |d| d.opacity(0.).pointer_events_none())
        .hover(|d| d.bg(color(&theme.toolbar_hover)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click({
            let (shell, id, url) = (shell.clone(), id.clone(), url.clone());
            move |_, _, cx| update_store(&shell, cx, |b| b.open_panel(&id, &url))
        })
        .on_mouse_down(MouseButton::Right, {
            let shell = shell.clone();
            let tab = tab.as_ref().map(|t| t.id.clone());
            move |_, window, cx| {
                cx.stop_propagation();
                if let Some(tab) = &tab {
                    crate::site::url_menu(&shell, tab, window, cx);
                }
            }
        })
        .child(
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .child(label)
        .when_some(loading, |d, progress| {
            d.child(
                div()
                    .absolute()
                    .left(px(8.))
                    .bottom_0()
                    .h(px(1.5))
                    .rounded(px(1.))
                    .w(gpui::relative((progress * 0.96) as f32))
                    .bg(color(&theme.accent))
                    .opacity(0.85),
            )
        });
    let button =
        |key: &'static str, symbol: &'static str, size: f32, enabled: bool, tip: &'static str| {
            div()
                .id(key)
                .size(px(BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .role(Role::Button)
                .aria_label(tip)
                .tooltip(bay_widgets::tooltip(tip))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(enabled, |b| {
                    b.hover(|b| b.bg(color(&theme.toolbar_hover)))
                        .active(|b| b.bg(color(&theme.toolbar_pressed)))
                })
                .child(Icon::new(symbol).size(size).color(color(if enabled {
                    &theme.icon
                } else {
                    &theme.icon_disabled
                })))
        };
    let copy = button(
        "little-bay-copy",
        if copied { "checkmark" } else { "link" },
        14.,
        !url.is_empty(),
        bay_widgets::tokens::hint("Copy Link (⇧⌘C)", "Copy Link (Ctrl+Shift+C)"),
    )
    .on_click({
        let (id, url, shell, tab) = (
            id.clone(),
            url.clone(),
            shell.clone(),
            tab.as_ref().map(|t| t.id.clone()),
        );
        cx.listener(move |_, _, _, cx| {
            if url.is_empty() {
                return;
            }
            if let Some(tab) = &tab {
                crate::site::copy_page_url(&shell, tab, cx);
            }
            COPIED.with_borrow_mut(|c| c.insert(id.clone(), std::time::Instant::now()));
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1450))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        })
    });
    let open = button(
        "little-bay-open",
        "arrow.up.left.and.arrow.down.right",
        13.,
        true,
        bay_widgets::tokens::hint("Open in Bay (⌘O)", "Open in Bay (Ctrl+O)"),
    )
    .on_click({
        let (shell, id) = (shell.clone(), id.clone());
        move |_, _, cx: &mut App| {
            update_store(&shell, cx, |b| {
                bay_runtime::little_bay::open_in_main_window(b, &id);
            })
        }
    });
    let room = crate::platform::caption::room();
    let field_left = if cfg!(target_os = "macos") {
        FIELD_LEFT
    } else if room.left > 0. {
        room.left + INSET
    } else {
        INSET
    };
    let picker = space_picker(view, theme, width - field_left - room.right >= 390., cx);
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(BAR_HEIGHT))
        .on_mouse_down(MouseButton::Left, |event, window: &mut Window, _| {
            if event.click_count == 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .on_mouse_down(
            MouseButton::Right,
            crate::platform::caption::on_titlebar_right_click,
        )
        .child(
            div()
                .absolute()
                .left(px(field_left))
                .right(px(INSET + room.right))
                .top(px((BAR_HEIGHT - FIELD_HEIGHT) / 2.))
                .h(px(FIELD_HEIGHT))
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .mr(px(4.))
                        .when(tab.is_some(), |d| d.child(field)),
                )
                .child(copy)
                .children(picker)
                .child(open),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_rows_show_an_emoji_and_keep_the_dot_otherwise() {
        let mut space = bay_state::store::default_space();
        let row = space_row(&space, false, false);
        assert_eq!(row.emoji.as_deref(), Some("🏠"));
        assert_eq!(row.swatch.as_deref(), Some("#3A6073"));

        space.icon = Some("symbol:house.fill".into());
        assert_eq!(space_row(&space, false, true).emoji, None);

        space.icon = None;
        let row = space_row(&space, true, false);
        assert_eq!(row.emoji, None);
        assert_eq!(row.swatch.as_deref(), Some("#3A6073"));
        assert!(row.checked && !row.enabled);
    }
}
