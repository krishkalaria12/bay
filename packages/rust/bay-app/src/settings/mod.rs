//! The Settings window (components/settings/SettingsWindow.tsx): its own window, as macOS's System Settings: a
//! sidebar of the panes under a search field, and the chosen pane beside it under Back and Forward. One at a time; ⌘,
//! brings it back.

pub(crate) mod controls;
mod focus_ring;
mod motion_probe;
mod panes;

use bay_runtime::settings_nav::{Nav, item_of};
use bay_theme::Theme;
use bay_widgets::text_input::{TextChanged, TextInput, TextSubmitted};
use bay_widgets::{Icon, color};
use gpui::{
    App, AppContext, Bounds, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, div, point,
    prelude::FluentBuilder, px, size,
};

use crate::app::Shell;

pub use panes::check_sync_sheet;
pub use panes::open_sync_sheet;
pub use panes::restore_app_icon;

const SIDEBAR_WIDTH: f32 = 220.;
/// Widevine's component id (@bay/chromium WIDEVINE_COMPONENT_ID).
const WIDEVINE: &str = "oimompecagnajdejgnnjijobebaeigek";

gpui::actions!(settings_window, [SubmitSearch]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new(
        "enter",
        SubmitSearch,
        Some("SettingsSearch"),
    )]);
}
const TOOLBAR_HEIGHT: f32 = 52.;

pub struct SettingsWindow {
    _closed: gpui::Subscription,
    shell: Entity<Shell>,
    focus: gpui::FocusHandle,
    modal_focus: gpui::FocusHandle,
    modal_active: bool,
    background_focus: Option<gpui::FocusHandle>,
    pub nav: Nav,
    rendered_pane: String,
    search: Entity<TextInput>,
    scroll: ScrollHandle,
    awake_field: Entity<TextInput>,
    awake_error: Option<String>,
    /// Add Search Engine, or one being edited (Search's EngineSheet).
    engine_sheet: Option<EngineSheet>,
    /// The space whose details show, and its draft name.
    space_name: Option<(String, Entity<TextInput>)>,
    /// Clear Browsing Data for a space, while it shows.
    clear: Option<Entity<crate::pages::clear_data::ClearData>>,
    /// A setting chosen in the search waits to be scrolled to; and which mark is current (a later one replaces it).
    scroll_to_mark: bool,
    scroll_animation: Option<bay_runtime::motion::Tween>,
    marks: u64,
    /// A space's icon picker, open under its Icon row.
    pub icon_grid: Option<(String, Entity<crate::icon_grid::IconGrid>)>,
    pub space_reorder: bay_runtime::settings_panes::reorder::Reorder,
    /// Advanced's web engine rows: Chromium's version, and Widevine's (None until asked; Some(None) when absent).
    pub chromium_version: Option<String>,
    pub widevine: Option<Option<String>>,
    asked_engine: bool,
    /// What Privacy, Passwords, Autofill and Extensions read from the engine, and their sheet.
    pub data: panes::data::PaneData,
    /// The later panes' fields, recording and sheets.
    pub pane_state: panes::PaneState,
}

/// The engine sheet's fields: a custom engine edited (its id), or a new one (a common shortcut's, `preset`).
pub struct EngineSheet {
    editing: Option<String>,
    preset: bool,
    name: Entity<TextInput>,
    keyword: Entity<TextInput>,
    url: Entity<TextInput>,
    error: Option<String>,
}

/// Opens Settings at `pane` (and a space's, for Spaces, Passwords and Autofill), or brings it forward.
pub fn open(shell: &Entity<Shell>, pane: Option<&str>, space_id: Option<&str>, cx: &mut App) {
    let existing = shell.read(cx).settings_window;
    if let Some(handle) = existing
        && handle
            .update(cx, |view, window, cx| {
                if let Some(pane) = pane {
                    view.nav.go(pane, space_id);
                    view.scroll_to_mark = false;
                    view.scroll_animation = None;
                    view.pane_state.recording = None;
                    controls::set_mark(None);
                }
                window.activate_window();
                cx.notify();
            })
            .is_ok()
    {
        return;
    }
    // Windows.swift openAux: 820 × 640, at least 720 × 480, the traffic lights where macOS puts them.
    let bounds = Bounds::centered(None, size(px(820.), px(640.)), cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Settings".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(720.), px(480.))),
        ..WindowOptions::default()
    };
    let (shell_for_view, pane, space_id) = (
        shell.clone(),
        pane.map(str::to_owned),
        space_id.map(str::to_owned),
    );
    let handle: Option<WindowHandle<SettingsWindow>> = crate::platform::open_auxiliary_window(
        cx,
        crate::platform::AuxiliaryWindowKind::Settings,
        options,
        move |window, cx| {
            cx.new(|cx| {
                let mut view = SettingsWindow::new(shell_for_view, window, cx);
                if let Some(pane) = pane.as_deref() {
                    view.nav.go(pane, space_id.as_deref());
                }
                view
            })
        },
    )
    .ok();
    shell.update(cx, |shell, _| shell.settings_window = handle);
}

/// Settings › Live Folders with a service's Connect sheet open (the dev harness's way in).
pub fn open_live_connect(shell: &Entity<Shell>, source: &str, cx: &mut App) {
    open(shell, Some("liveFolders"), None, cx);
    if let Some(handle) = shell.read(cx).settings_window {
        let source = source.to_owned();
        let _ = handle.update(cx, |view, window, cx| {
            panes::open_live_sheet(view, &source, window, cx)
        });
    }
}

/// The development harness reads pane identity and readiness without exposing any field values.
pub fn describe(handle: Option<WindowHandle<SettingsWindow>>, cx: &App) -> serde_json::Value {
    let view = handle.and_then(|handle| handle.read(cx).ok());
    view.map_or(serde_json::Value::Null, |view| {
        serde_json::json!({
            "pane": view.nav.pane,
            "ready": view.nav.pane != "privacy" || view.data.blocker.value.is_some(),
            "scrolling": view.scroll_to_mark || view.scroll_animation.is_some(),
            "scrollY": f32::from(view.scroll.offset().y),
            "sheet": view.data.sheet.is_some(),
            "engineSheet": view.engine_sheet.is_some(),
            "engineRule": view.pane_state.engine_rule.is_some(),
            "liveSheet": view.pane_state.live_sheet.is_some(),
            "pluginSheet": view.pane_state.plugin_sheet.is_some(),
            "recording": view.pane_state.recording.is_some(),
            "searchLength": view.search.read(cx).text().len(),
            "shortcutSearchLength": view.pane_state.shortcut_query.as_ref().map_or(0, |field| field.read(cx).text().len()),
            "spaceNameDraft": view.space_name.as_ref().map(|(_, field)| field.read(cx).text().to_string()),
            "geometry": controls::geometry(),
            "motion": motion_probe::describe(),
        })
    })
}

/// Opens a searched setting through the same navigation and scroll path as the Settings search.
pub fn dev(request: &serde_json::Value, shell: &Entity<Shell>, cx: &mut App) {
    if std::env::var("BAY_BACKGROUND").as_deref() == Ok("1") {
        if let Some(id) = request["recordMotion"].as_str() {
            motion_probe::start(id.to_owned());
            return;
        }
        if let Some(reduced) = request["reduceMotion"].as_bool() {
            cx.set_reduce_motion(reduced);
            return;
        }
    }
    // The DNS template sheets the Secure DNS pop-up opens, which the harness can't choose from its menu.
    if let Some(kind @ ("dnsCustom" | "dnsNextdns")) =
        request.get("sheet").and_then(serde_json::Value::as_str)
    {
        open(shell, Some("privacy"), None, cx);
        if let Some(handle) = shell.read(cx).settings_window {
            let _ = handle.update(cx, |view, window, cx| {
                panes::open_dns_sheet(view, kind == "dnsNextdns", String::new(), window, cx);
            });
        }
        return;
    }
    if request.get("sheet").and_then(serde_json::Value::as_str) == Some("whatsSent") {
        open(shell, Some("privacy"), None, cx);
        if let Some(handle) = shell.read(cx).settings_window {
            let _ = handle.update(cx, |view, _, cx| {
                view.data.sheet = Some(panes::data::Sheet::WhatsSent);
                cx.notify();
            });
        }
        return;
    }
    let entry = request
        .get("setting")
        .and_then(serde_json::Value::as_str)
        .and_then(|id| {
            bay_runtime::settings_nav::settings()
                .iter()
                .find(|entry| entry.id == id)
        });
    let Some(entry) = entry else { return };
    open(shell, Some(&entry.pane), None, cx);
    if let Some(handle) = shell.read(cx).settings_window {
        let _ = handle.update(cx, |view, _, cx| view.go_setting(entry, cx));
    }
}

impl SettingsWindow {
    fn follow_blocker(cx: &mut Context<Self>) {
        use futures::StreamExt;
        let (to, mut changes) = futures::channel::mpsc::unbounded::<bool>();
        crate::platform::services::subscribe("settings", move |name, _| {
            if name == "settings.blockerChanged" {
                let _ = to.unbounded_send(true);
            } else if name == "settings.colorsChanged" {
                focus_ring::invalidate();
                let _ = to.unbounded_send(false);
            }
        });
        crate::platform::services::call("settings.watch", &serde_json::json!({}), |_| ());
        cx.spawn(async move |this, cx| {
            while let Some(blocker) = changes.next().await {
                if this
                    .update(cx, |this, cx| {
                        if blocker {
                            this.data.blocker.reset();
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn new(shell: Entity<Shell>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        window.set_hover_suppression_on_keyboard(false);
        // The app's appearance lands on the window after the setting changes; GPUI doesn't redraw for it on its own.
        window
            .observe_window_appearance(|window, _| window.refresh())
            .detach();
        Self::follow_blocker(cx);
        bay_runtime::settings_panes::set_local_grouping(|n| {
            crate::platform::services::ask("settings.grouped", &serde_json::json!({ "n": n }))
                .as_str()
                .map(str::to_owned)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let search = cx.new(|cx| {
            let mut field = TextInput::new("Search", cx);
            field.set_accessibility_label("Search Settings", cx);
            field
        });
        let awake_field = cx.new(|cx| {
            let mut field = TextInput::new("example.com", cx);
            field.set_accessibility_label("Always keep these sites awake", cx);
            field
        });
        controls::remember_field(&awake_field);
        for field in [&search, &awake_field] {
            cx.subscribe_in(
                field,
                window,
                |this: &mut Self, field, _: &TextChanged, _, cx| {
                    if *field == this.awake_field {
                        this.awake_error = None;
                    }
                    cx.notify();
                },
            )
            .detach();
        }
        cx.subscribe_in(
            &awake_field,
            window,
            |this: &mut Self, _, _: &TextSubmitted, _, cx| this.add_awake_site(cx),
        )
        .detach();
        cx.observe_in(&shell, window, |_, _, _, cx| cx.notify())
            .detach();
        let shell_for_close = shell.clone();
        let id = window.window_handle().window_id();
        let closed = crate::platform::on_auxiliary_window_closed(window, cx, move |cx| {
            let current = shell_for_close.read(cx).settings_window;
            if current.is_some_and(|handle| gpui::AnyWindowHandle::from(handle).window_id() == id) {
                shell_for_close.update(cx, |shell, _| shell.settings_window = None);
                crate::prompts::window_gone(crate::prompts::SETTINGS, cx);
            }
        });
        Self {
            _closed: closed,
            shell,
            modal_focus: cx.focus_handle().tab_stop(false),
            modal_active: false,
            background_focus: Some(focus.clone()),
            focus,
            nav: Nav::default(),
            rendered_pane: String::new(),
            search,
            scroll: ScrollHandle::new(),
            awake_field,
            awake_error: None,
            engine_sheet: None,
            space_name: None,
            clear: None,
            scroll_to_mark: false,
            scroll_animation: None,
            marks: 0,
            icon_grid: None,
            space_reorder: Default::default(),
            chromium_version: None,
            widevine: None,
            asked_engine: false,
            data: Default::default(),
            pane_state: panes::PaneState::default(),
        }
    }

    /// Opens the engine sheet on a custom engine (`editing`), a common shortcut's (`preset`), or empty.
    pub fn open_engine_sheet(
        &mut self,
        editing: Option<String>,
        preset: bool,
        values: (&str, &str, &str),
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = |placeholder: &'static str, value: &str, cx: &mut Context<Self>| {
            let value = value.to_owned();
            let field = cx.new(|cx| {
                let mut f = TextInput::new(placeholder, cx);
                f.set_text_size(13., cx);
                f.set_text(value, cx);
                f.move_to_end(cx);
                f
            });
            controls::remember_field(&field);
            field
        };
        let name = field("Wikipedia", values.0, cx);
        let keyword = field("w", values.1, cx);
        let url = field(
            "https://en.wikipedia.org/w/index.php?search=%s",
            values.2,
            cx,
        );
        self.engine_sheet = Some(EngineSheet {
            editing,
            preset,
            name,
            keyword,
            url,
            error: None,
        });
        cx.notify();
    }

    fn save_engine(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.engine_sheet else {
            return;
        };
        let input = bay_state::store::EngineInput {
            name: sheet.name.read(cx).text().to_owned(),
            keyword: sheet.keyword.read(cx).text().to_owned(),
            url: sheet.url.read(cx).text().to_owned(),
        };
        let editing = sheet.editing.clone();
        let mut result = Ok(());
        crate::app::update_store(&self.shell, cx, |b| {
            result = match &editing {
                Some(id) => b.update_custom_engine(id, &input),
                None => b.add_custom_engine(&input).map(|_| ()),
            };
        });
        match result {
            Ok(()) => self.engine_sheet = None,
            Err(error) => {
                if let Some(sheet) = self.engine_sheet.as_mut() {
                    sheet.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    fn delete_engine(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.engine_sheet.as_ref().and_then(|s| s.editing.clone()) {
            crate::app::update_store(&self.shell, cx, |b| b.remove_custom_engine(&id));
        }
        self.engine_sheet = None;
        cx.notify();
    }

    /// The details' draft commits on Return or blur (SpaceDetailsPane commitName).
    fn commit_space_name(&mut self, id: &str, field: &Entity<TextInput>, cx: &mut Context<Self>) {
        let name = field.read(cx).text().trim().to_owned();
        if name.is_empty() {
            let previous = self
                .shell
                .read(cx)
                .store
                .spaces
                .get(id)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            field.update(cx, |field, cx| field.set_text(previous, cx));
        } else {
            crate::app::update_store(&self.shell, cx, |b| {
                b.update_space(
                    id,
                    bay_state::store::SpacePatch {
                        name: Some(name),
                        ..Default::default()
                    },
                )
            });
        }
        cx.notify();
    }

    /// The details' field follows the selected space, preserving the draft while it stays selected.
    fn follow_space_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = (self.nav.pane == "spaces")
            .then(|| self.nav.space_id.clone())
            .flatten();
        if self.space_name.as_ref().map(|(id, _)| id) == shown.as_ref() {
            return;
        }
        self.space_name = shown.map(|id| {
            let name = self
                .shell
                .read(cx)
                .store
                .spaces
                .get(&id)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let field = cx.new(|cx| {
                let mut f = TextInput::new("Name", cx);
                f.set_text_size(13., cx);
                f.set_text(name, cx);
                f.move_to_end(cx);
                f
            });
            controls::remember_field(&field);
            let space = id.clone();
            cx.subscribe_in(
                &field,
                window,
                move |this: &mut Self, field, _: &TextSubmitted, _, cx| {
                    this.commit_space_name(&space, field, cx)
                },
            )
            .detach();
            let (space, weak_field) = (id.clone(), field.downgrade());
            cx.on_blur(&field.focus_handle(cx), window, move |this, _, cx| {
                if let Some(field) = weak_field.upgrade() {
                    this.commit_space_name(&space, &field, cx);
                }
            })
            .detach();
            (id, field)
        });
    }

    /// A setting the search found: its pane, scrolled to it, and marked for a moment (useSearchHighlight).
    fn go_setting(
        &mut self,
        entry: &bay_runtime::settings_nav::SettingEntry,
        cx: &mut Context<Self>,
    ) {
        self.go(&entry.pane, cx);
        let top = self.shell.read(cx).store.settings.str("tabLayout") == Some("top");
        let title = entry
            .top_tabs_title
            .clone()
            .filter(|_| top)
            .unwrap_or_else(|| entry.title.clone());
        controls::set_mark(Some(title));
        self.scroll_to_mark = true;
        self.marks += 1;
        let mark = self.marks;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.marks == mark {
                    controls::set_mark(None);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Scrolls the marked row into view once it has been drawn (60 points under the top, as the React app's).
    fn follow_mark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.scroll_to_mark {
            return;
        }
        match controls::mark_bounds() {
            Some(row) => {
                self.scroll_to_mark = false;
                let view = self.scroll.bounds();
                let offset = self.scroll.offset();
                let top = f32::from(row.top() - view.top() - offset.y);
                self.scroll_animation = Some(bay_runtime::settings_panes::scroll::to(
                    f32::from(offset.y) as f64,
                    -(top - 60.).max(0.) as f64,
                    crate::motion::now(),
                ));
                cx.notify();
            }
            None => cx.on_next_frame(window, |_, _, cx| cx.notify()),
        }
    }

    fn animate_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(motion) = self.scroll_animation else {
            return;
        };
        let now = crate::motion::now();
        self.scroll
            .set_offset(point(px(0.), px(motion.value(now) as f32)));
        if motion.done(now) {
            self.scroll_animation = None;
        } else {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    /// ↩ in the search: the first pane it names, else the first setting it found.
    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().to_owned();
        if let Some(pane) = search(&query).into_iter().flatten().next() {
            return self.go(pane.id, cx);
        }
        if let Some(entry) = find_settings(&query).first() {
            let entry = (*entry).clone();
            self.go_setting(&entry, cx);
        }
    }

    /// Change… under a space's Icon row: the picker opens there, or closes (Done); a choice is the space's icon.
    pub fn toggle_icon_grid(&mut self, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.icon_grid.take().is_some() {
            return cx.notify();
        }
        let current = self
            .shell
            .read(cx)
            .store
            .spaces
            .get(space)
            .and_then(|s| s.icon.clone());
        let shell = self.shell.clone();
        let grid = cx.new(|cx| {
            crate::icon_grid::IconGrid::new(
                shell,
                None,
                &crate::space_icons::SPACE_SYMBOLS,
                current,
                (12, 30., 4),
                true,
                window,
                cx,
            )
        });
        let space_id = space.to_owned();
        cx.subscribe(
            &grid,
            move |this, _, chosen: &crate::icon_grid::IconChosen, cx| {
                let (space, icon) = (space_id.clone(), chosen.0.clone());
                crate::app::update_store(&this.shell, cx, |b| {
                    b.update_space(
                        &space,
                        bay_state::store::SpacePatch {
                            icon: Some(icon),
                            ..Default::default()
                        },
                    )
                });
            },
        )
        .detach();
        self.icon_grid = Some((space.to_owned(), grid));
        cx.notify();
    }

    /// Advanced shown: the engine's version, and whether Widevine is in (it can't play protected video without).
    fn ask_engine(&mut self, cx: &mut Context<Self>) {
        if self.nav.pane != "advanced" || self.asked_engine {
            return;
        }
        self.asked_engine = true;
        let view = cx.weak_entity();
        crate::platform::answer(cx, crate::platform::about::engine_info, move |info, cx| {
            let _ = view.update(cx, |view, cx| {
                view.chromium_version = info.and_then(|i| {
                    i["chromiumVersion"]
                        .as_str()
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                });
                cx.notify();
            });
        });
        let this = cx.entity().downgrade();
        let (tx, rx) = futures::channel::oneshot::channel::<Option<serde_json::Value>>();
        crate::platform::about::components(move |list| {
            let _ = tx.send(list);
        });
        cx.spawn(async move |_, cx| {
            let list = rx.await.ok().flatten();
            let version = list.as_ref().and_then(|l| l.as_array()).and_then(|l| {
                l.iter()
                    .find(|c| c.get("id").and_then(|v| v.as_str()) == Some(WIDEVINE))
                    .and_then(|c| c.get("version").and_then(|v| v.as_str()))
                    .filter(|v| *v != "0.0.0.0")
                    .map(str::to_owned)
            });
            let _ = this.update(cx, |this, cx| {
                this.widevine = Some(version);
                cx.notify();
            });
        })
        .detach();
    }

    /// A space's Clear… (ClearDataDialog over Settings).
    pub fn open_clear(&mut self, space: &str, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        let space = space.to_owned();
        let dialog = cx.new(|_| crate::pages::clear_data::ClearData::new(shell, space, None));
        cx.subscribe(
            &dialog,
            |this, _, _: &crate::pages::clear_data::ClearDataDone, cx| {
                this.clear = None;
                cx.notify();
            },
        )
        .detach();
        self.clear = Some(dialog);
        cx.notify();
    }

    fn close_engine_sheet(&mut self, cx: &mut Context<Self>) {
        self.engine_sheet = None;
        cx.notify();
    }

    fn engine_sheet_view(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let sheet = self.engine_sheet.as_ref()?;
        let title = match (&sheet.editing, sheet.preset) {
            (Some(_), _) => "Edit Search Engine",
            (None, true) => "Customize Search Shortcut",
            (None, false) => "Add Search Engine",
        };
        let field = |label: &str, input: &Entity<TextInput>| {
            div()
                .mt(px(12.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .mb(px(5.))
                        .text_size(px(11.5))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(label.to_owned())),
                )
                .child(controls::field_box(theme, input, None))
        };
        let editing = sheet.editing.is_some();
        let panel = div()
            .id("engine-sheet")
            .relative()
            .child(controls::probe("sheet-search-engine"))
            .w(px(440.))
            .max_h(gpui::relative(0.9))
            .p(px(20.))
            .flex()
            .flex_col()
            .rounded(px(14.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(color(&theme.panel_border))
            .shadow(controls::sheet_shadow(theme))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(div().text_size(px(15.)).font_weight(gpui::FontWeight::SEMIBOLD).child(title))
            .child(field("Name", &sheet.name))
            .child(field("Shortcut", &sheet.keyword))
            .child(
                div()
                    .mt(px(5.))
                    .text_size(px(11.5))
                    .text_color(color(&theme.text_secondary))
                    .child("Enter the shortcut without !. For example, yt works as !yt in DuckDuckGo-style mode."),
            )
            .child(field("URL with %s in place of the query", &sheet.url))
            .when_some(sheet.error.clone(), |d, error| {
                d.child(
                    div()
                        .mt(px(10.))
                        .text_size(px(12.))
                        .text_color(color("#FF453A"))
                        .child(SharedString::from(error)),
                )
            })
            .child(
                div()
                    .mt(px(18.))
                    .flex()
                    .gap(px(8.))
                    .when(editing, |d| {
                        d.child(
                            controls::button("engine-delete", "Delete", controls::ButtonKind::Destructive, None, true, theme)
                                .on_click(cx.listener(|this, _, _, cx| this.delete_engine(cx))),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        crate::settings::controls::push_button("engine-cancel", "Cancel", false, theme)
                            .on_click(cx.listener(|this, _, _, cx| this.close_engine_sheet(cx))),
                    )
                    .child(
                        crate::settings::controls::push_button("engine-save", if editing { "Save" } else { "Add" }, true, theme)
                            .on_click(cx.listener(|this, _, _, cx| this.save_engine(cx))),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("engine-sheet-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(color(if theme.dark {
                            "rgba(0,0,0,0.35)"
                        } else {
                            "rgba(0,0,0,0.15)"
                        }))
                        .on_click(cx.listener(|this, _, _, cx| this.close_engine_sheet(cx))),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(panel),
                )
                .into_any_element(),
        )
    }

    fn theme(&self, window: &Window, cx: &App) -> Theme {
        let look = bay_theme::LookInputs {
            contrast: crate::a11y::increase_contrast(),
            app_dark: matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ),
            ..Default::default()
        };
        bay_theme::theme_for(&bay_theme::theme_key(
            &self.shell.read(cx).store,
            None,
            None,
            &look,
        ))
    }

    fn go(&mut self, pane: &str, cx: &mut Context<Self>) {
        // Passwords and Autofill keep the space they were opened for.
        let space = matches!(pane, "passwords" | "autofill")
            .then(|| self.nav.space_id.clone())
            .flatten();
        self.nav.go(pane, space.as_deref());
        self.pane_state.recording = None;
        self.scroll_to_mark = false;
        self.scroll_animation = None;
        controls::set_mark(None);
        cx.notify();
    }

    /// Keep awake › Add (AwakeSites add): the site as the setting keeps it, once.
    fn add_awake_site(&mut self, cx: &mut Context<Self>) {
        let input = self.awake_field.read(cx).text().to_owned();
        let Some(site) = bay_state::store::normalize_awake_site(&input) else {
            self.awake_error = Some("Enter a website such as example.com.".to_owned());
            return cx.notify();
        };
        crate::app::update_store(&self.shell, cx, |b| {
            let mut sites: Vec<serde_json::Value> = b
                .settings
                .value("awakeSites")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default();
            if !sites.iter().any(|s| s.as_str() == Some(site.as_str())) {
                sites.push(serde_json::Value::String(site.clone()));
                b.update_settings([("awakeSites".to_owned(), serde_json::Value::Array(sites))]);
            }
        });
        self.awake_field.update(cx, |f, cx| f.set_text("", cx));
        self.awake_error = None;
        cx.notify();
    }

    fn sidebar(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let ink = if theme.dark { "255,255,255" } else { "0,0,0" };
        let selected_fill = color(&format!(
            "rgba({ink},{})",
            if theme.dark { 0.12 } else { 0.08 }
        ));
        let hover_fill = color(&format!(
            "rgba({ink},{})",
            if theme.dark { 0.05 } else { 0.035 }
        ));
        let query = self.search.read(cx).text().to_owned();
        let sections = search(&query);
        let found = find_settings(&query);
        let empty = sections.iter().all(Vec::is_empty);
        let current = self.nav.pane.clone();
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(color(if theme.dark { "#2A2A2A" } else { "#E8E8E8" }))
            .border_r(px(1.))
            .border_color(color(if theme.dark {
                "rgba(0,0,0,0.5)"
            } else {
                "rgba(0,0,0,0.08)"
            }))
            .child(
                div().mt(px(TOOLBAR_HEIGHT)).px(px(10.)).child(
                    div()
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(8.))
                        .bg(color(if theme.dark {
                            "rgba(255,255,255,0.08)"
                        } else {
                            "rgba(0,0,0,0.06)"
                        }))
                        .child(
                            div()
                                .size(px(14.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new("magnifyingglass")
                                        .size(12.)
                                        .color(color(&theme.text_secondary)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .key_context("SettingsSearch")
                                .on_action(cx.listener(|this, _: &SubmitSearch, _, cx| {
                                    this.submit_search(cx)
                                }))
                                .child(self.search.clone()),
                        ),
                ),
            )
            .child(
                div()
                    .id("settings-sidebar")
                    .flex_1()
                    .overflow_y_scroll()
                    .px(px(10.))
                    .pt(px(10.))
                    .pb(px(16.))
                    .children(sections.into_iter().enumerate().map(|(i, items)| {
                        div()
                            .when(i > 0, |d| d.mt(px(18.)))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(items.into_iter().map(|item| {
                                let selected = item.id == current;
                                div()
                                    .id(item.id)
                                    .h(px(30.))
                                    .px(px(6.))
                                    .flex()
                                    .items_center()
                                    .gap(px(9.))
                                    .rounded(px(8.))
                                    .when(selected, |d| d.bg(selected_fill))
                                    .when(!selected, |d| d.hover(move |d| d.bg(hover_fill)))
                                    .role(gpui::Role::Button)
                                    .focusable()
                                    .tab_stop(true)
                                    .keyboard_click_on_key_down()
                                    .on_focus_visible_paint(crate::settings::focus_ring::painter(
                                        theme.dark,
                                    ))
                                    .aria_label(item.title)
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.go(item.id, cx)),
                                    )
                                    .child(
                                        div()
                                            .size(px(22.))
                                            .rounded(px(6.))
                                            .bg(color(item.color))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                Icon::new(item.icon)
                                                    .size(12.)
                                                    .weight(600)
                                                    .color(gpui::white().into()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(13.))
                                            .when(selected, |d| {
                                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                                            })
                                            .text_color(color(&theme.text_primary))
                                            .child(item.title),
                                    )
                            }))
                    }))
                    .when(!found.is_empty(), |d| {
                        d.child(
                            div()
                                .when(!empty, |d| d.mt(px(18.)))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .pb(px(4.))
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(color(&theme.text_tertiary))
                                        .child("Settings"),
                                )
                                .children(found.iter().map(|entry| {
                                    let pane = item_of(&entry.pane);
                                    let entry = (*entry).clone();
                                    let title = entry_title(&entry);
                                    div()
                                        .id(SharedString::from(format!("found-{}", entry.id)))
                                        .px(px(6.))
                                        .py(px(5.))
                                        .flex()
                                        .items_center()
                                        .gap(px(9.))
                                        .rounded(px(8.))
                                        .hover(move |d| d.bg(hover_fill))
                                        .role(gpui::Role::Button)
                                        .focusable()
                                        .tab_stop(true)
                                        .keyboard_click_on_key_down()
                                        .on_focus_visible_paint(
                                            crate::settings::focus_ring::painter(theme.dark),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.go_setting(&entry, cx)
                                        }))
                                        .child(
                                            div()
                                                .size(px(22.))
                                                .flex_none()
                                                .rounded(px(6.))
                                                .bg(color(pane.color))
                                                .opacity(0.85)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    Icon::new(pane.icon)
                                                        .size(12.)
                                                        .weight(600)
                                                        .color(gpui::white().into()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .text_color(color(&theme.text_primary))
                                                        .child(SharedString::from(title)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(color(&theme.text_tertiary))
                                                        .child(pane.title),
                                                ),
                                        )
                                })),
                        )
                    })
                    .when(empty && found.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(8.))
                                .text_size(px(12.))
                                .text_color(color(&theme.text_tertiary))
                                .child("No Results"),
                        )
                    }),
            )
    }

    fn back_forward(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let line = color(if theme.dark {
            "rgba(255,255,255,0.12)"
        } else {
            "rgba(0,0,0,0.1)"
        });
        let arrow = |id: &'static str, icon: &'static str, enabled: bool| {
            div()
                .id(id)
                .w(px(34.))
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .role(gpui::Role::Button)
                .when(enabled, |d| {
                    d.focusable()
                        .tab_stop(true)
                        .keyboard_click_on_key_down()
                        .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                        .active(|d| d.opacity(0.6))
                })
                .child(
                    Icon::new(icon)
                        .size(13.)
                        .weight(600)
                        .color(color(if enabled {
                            &theme.text_primary
                        } else {
                            &theme.icon_disabled
                        })),
                )
        };
        div()
            .h(px(30.))
            .flex()
            .items_center()
            .rounded(px(15.))
            .border(px(1.))
            .border_color(line)
            .child(
                arrow("settings-back", "chevron.left", self.nav.can_go_back())
                    .aria_label("Back")
                    .tooltip(bay_widgets::tooltip("Back"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.nav.go_back();
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(line))
            .child(
                arrow(
                    "settings-forward",
                    "chevron.right",
                    self.nav.can_go_forward(),
                )
                .aria_label("Forward")
                .tooltip(bay_widgets::tooltip("Forward"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.nav.go_forward();
                    cx.notify();
                })),
            )
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane_key = format!("{}:{:?}", self.nav.pane, self.nav.space_id);
        if self.rendered_pane != pane_key {
            self.space_reorder.cancel_on_exit(crate::motion::now());
            self.rendered_pane = pane_key;
            self.scroll.set_offset(point(px(0.), px(0.)));
            self.scroll_animation = None;
            self.pane_state.recording = None;
            self.pane_state.shortcut_query = None;
            self.pane_state.shortcut_filter = Default::default();
            self.pane_state.hovered_field = None;
            self.awake_field
                .update(cx, |field, cx| field.set_text("", cx));
            self.awake_error = None;
            self.data.password_search = None;
            self.data.import_status.clear();
            self.data.export_status.clear();
            self.data.extension_link = None;
        }
        let spaces = &self.shell.read(cx).store.spaces;
        self.data
            .space
            .retain(|_, space| spaces.contains_key(space));
        if self
            .nav
            .space_id
            .as_ref()
            .is_some_and(|space| !spaces.contains_key(space))
        {
            let pane = self.nav.pane.clone();
            self.nav.go(&pane, None);
            self.space_name = None;
            self.clear = None;
        }
        crate::telemetry::settings(&self.nav.pane);
        controls::prepare(
            format!(
                "{:?}:{}:{:?}",
                cx.entity().entity_id(),
                self.nav.pane,
                self.nav.space_id
            ),
            cx.reduce_motion(),
        );
        let theme = self.theme(window, cx);
        // The sidebar's search and Keep awake's field at 13 points, their placeholders in the theme's greys.
        let (placeholder, tertiary) = (
            gpui::Hsla::from(color(&theme.placeholder)),
            gpui::Hsla::from(color(&theme.text_tertiary)),
        );
        self.search.update(cx, |f, cx| {
            f.style(placeholder, 13., cx);
            f.set_selection_color(color(&theme.selection).into(), cx);
            f.set_cursor_color(color(&theme.text_primary).into(), cx);
            f.set_tab_navigation(true, cx);
        });
        self.awake_field
            .update(cx, |f, cx| f.style(tertiary, 13., cx));
        let title = {
            let b = &self.shell.read(cx).store;
            match (&self.nav.space_id, self.nav.pane.as_str()) {
                (Some(space), "spaces") => b
                    .spaces
                    .get(space)
                    .map_or_else(|| "Spaces".to_owned(), |s| s.name.clone()),
                (_, pane) => item_of(pane).title.to_owned(),
            }
        };
        self.follow_space_name(window, cx);
        self.follow_mark(window, cx);
        self.animate_scroll(window, cx);
        motion_probe::record(
            "settings-scroll",
            f32::from(self.scroll.offset().y),
            0,
            cx.reduce_motion(),
        );
        self.ask_engine(cx);
        let data_sheet = panes::data::sheet(self, &theme, cx);
        let body = panes::pane(self, &theme, cx);
        controls::style_fields(&theme, cx);
        let drag_listeners = panes::space_drag_events(self, window, cx);
        let sheet = self.engine_sheet_view(&theme, cx);
        let pane_sheet = panes::pane_sheet(self, &theme, cx);
        let dialog = crate::prompts::dialog_overlay(crate::prompts::SETTINGS, cx);
        let mut modal_layers: Vec<gpui::AnyElement> = sheet
            .into_iter()
            .chain(data_sheet)
            .chain(pane_sheet)
            .chain(dialog.map(|view| view.into_any_element()))
            .chain(self.clear.clone().map(|view| view.into_any_element()))
            .collect();
        let has_modal = !modal_layers.is_empty();
        if has_modal && !self.modal_active {
            if let Some(focused) = window.focused(cx)
                && self.focus.contains(&focused, window)
            {
                self.background_focus = Some(focused);
            }
            cx.on_next_frame(window, |this, window, cx| {
                if this.modal_active && !this.modal_focus.contains_focused(window, cx) {
                    window.focus_next_in(&this.modal_focus, false, cx);
                }
            });
        } else if !has_modal {
            if self.modal_active {
                let restore = self
                    .background_focus
                    .as_ref()
                    .filter(|focused| self.focus.contains(focused, window))
                    .unwrap_or(&self.focus);
                window.focus(restore, cx);
            }
            self.background_focus = window.focused(cx);
        }
        self.modal_active = has_modal;
        // Only the top sheet participates when a confirmation covers another sheet.
        let modal = modal_layers.pop().map(|top| {
            div()
                .absolute()
                .inset_0()
                .track_focus(&self.modal_focus)
                .child(top)
        });
        let caption_buttons = crate::caption::render_buttons(
            "settings",
            &theme,
            f32::from(window.viewport_size().width),
            TOOLBAR_HEIGHT,
            TOOLBAR_HEIGHT / 2.,
            0.,
            false,
            window,
            |window, _| window.remove_window(),
        );
        div()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .bg(color(if theme.dark { "#1E1E1E" } else { "#F2F2F2" }))
            .text_color(color(&theme.text_primary))
            // React Native's text keeps the font's own line height where none is given (about 1.2 of its size).
            .line_height(gpui::relative(1.23))
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                let modifiers = e.keystroke.modifiers;
                if e.keystroke.key == "tab"
                    && !modifiers.platform
                    && !modifiers.control
                    && !modifiers.alt
                    && !modifiers.function
                {
                    if this.modal_active {
                        window.focus_next_in(&this.modal_focus, modifiers.shift, cx);
                    } else if modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                panes::sheet_key(this, e, window, cx)
            }))
            .children(drag_listeners)
            .child(self.sidebar(&theme, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(TOOLBAR_HEIGHT))
                            .flex_none()
                            .px(px(14.))
                            .pr(px(14. + crate::caption::room().right))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .on_mouse_down(gpui::MouseButton::Left, |event, window, _| {
                                if event.click_count == 2 {
                                    window.zoom_window();
                                } else {
                                    window.start_window_move();
                                }
                            })
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                crate::caption::on_titlebar_right_click,
                            )
                            .child(self.back_forward(&theme, cx))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(SharedString::from(title)),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-pane")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .on_scroll(cx.listener(|this, _, _, cx| {
                                this.scroll_animation = None;
                                cx.notify();
                            }))
                            .flex()
                            .flex_col()
                            .items_center()
                            .pb(px(40.))
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(640.))
                                    .px(px(24.))
                                    .flex()
                                    .flex_col()
                                    .children(body),
                            ),
                    ),
            )
            .children(caption_buttons)
            .children(modal_layers)
            .children(modal)
    }
}

fn entry_title(entry: &bay_runtime::settings_nav::SettingEntry) -> String {
    entry.title.clone()
}

fn search(query: &str) -> Vec<Vec<bay_runtime::settings_nav::PaneItem>> {
    bay_runtime::settings_nav::search(query)
        .into_iter()
        .map(|items| {
            items
                .into_iter()
                .filter(|item| crate::platform::capabilities::settings_pane(item.id))
                .collect()
        })
        .collect()
}

fn find_settings(query: &str) -> Vec<&'static bay_runtime::settings_nav::SettingEntry> {
    bay_runtime::settings_nav::find_settings(query)
        .into_iter()
        .filter(|item| crate::platform::capabilities::settings_pane(&item.pane))
        .collect()
}
