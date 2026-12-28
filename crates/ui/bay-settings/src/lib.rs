//! The Settings window (components/settings/SettingsWindow.tsx): its own window, as macOS's System Settings: a
//! sidebar of the panes under a search field, and the chosen pane beside it under Back and Forward. One at a time; ⌘,
//! brings it back.

mod artwork;
pub mod controls;
mod host;
mod motion_probe;
mod note;
mod panes;
mod search;

use bay_runtime::settings_nav::{Found, Nav, Page, SECTIONS, Setting, moved};
use bay_runtime::settings_panes::awake_sites;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::text_input::{TextChanged, TextInput, TextSubmitted};
use bay_widgets::ui::{self, IconButton, ink};
use bay_widgets::{Icon, color};
use gpui::{
    App, AppContext, Bounds, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled, TitlebarOptions,
    Window, WindowBounds, WindowHandle, WindowOptions, div, point, prelude::FluentBuilder, px,
    size,
};

pub use crate::host::{Host, IconChosen, Place, SearchEnd, SettingsHost};
pub use crate::search::bind_keys;

pub use panes::{kit, named_icon, restore_app_icon};

const SIDEBAR_WIDTH: f32 = 220.;
/// Widevine's component id (@bay/chromium WIDEVINE_COMPONENT_ID).
const WIDEVINE: &str = "oimompecagnajdejgnnjijobebaeigek";

const TOOLBAR_HEIGHT: f32 = 52.;

pub struct SettingsWindow {
    layout_timing: bay_widgets::frames::LayoutTiming,
    _closed: gpui::Subscription,
    _observing: gpui::Subscription,
    pub host: Host,
    focus: gpui::FocusHandle,
    /// The page under the toolbar, focused when the control that opened it is gone: Tab then reaches its first one.
    page_focus: gpui::FocusHandle,
    modal_focus: gpui::FocusHandle,
    modal_active: bool,
    background_focus: Option<gpui::FocusHandle>,
    pub nav: Nav,
    rendered_pane: String,
    search: search::Search,
    scroll: ScrollHandle,
    awake_field: Entity<TextInput>,
    awake_error: Option<String>,
    /// Add Search Engine, or one being edited (Search's EngineSheet).
    engine_sheet: Option<EngineSheet>,
    /// The space whose details show, and its draft name.
    space_name: Option<(String, Entity<TextInput>)>,
    /// Clear Browsing Data for a space, while it shows.
    clear: Option<gpui::AnyView>,
    /// A setting chosen in the search waits to be scrolled to.
    scroll_to_mark: bool,
    scroll_animation: Option<bay_runtime::motion::Tween>,
    /// A space's icon picker, open under its Icon row.
    pub icon_grid: Option<(String, gpui::AnyView)>,
    pub space_reorder: bay_runtime::settings_panes::reorder::Reorder,
    /// Advanced's web engine rows: Chromium's version, and Widevine's (None until asked; Some(None) when absent).
    pub chromium_version: Option<String>,
    pub widevine: Option<Option<String>>,
    asked_engine: bool,
    /// What Privacy, Passwords, Autofill and Extensions read from the engine, and their sheet.
    pub data: panes::data::PaneData,
    /// The later panes' fields, recording and sheets.
    pub pane_state: panes::PaneState,
    /// What the app's panes keep while the window is open, one value of each type.
    slots: std::collections::HashMap<std::any::TypeId, Box<dyn std::any::Any>>,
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

/// The Settings window, the request opening it, and what was asked meanwhile.
#[derive(Default)]
struct Registry {
    positions: bay_widgets::PanelPositions,
    window: Option<WindowHandle<SettingsWindow>>,
    opening: bool,
    waiting: Vec<Waiting>,
}

/// A request made while the window was opening, run once it has.
type Waiting = Box<dyn FnOnce(&mut App)>;

impl gpui::Global for Registry {}

/// The Settings window, while it's open.
pub fn window(cx: &App) -> Option<WindowHandle<SettingsWindow>> {
    cx.try_global::<Registry>().and_then(|r| r.window)
}

/// Opens Settings at a section or page (and a space's, for Spaces, Passwords and Addresses and cards), or brings it
/// forward. A former pane's name leads to where its settings are now.
pub fn open(host: &Host, pane: Option<&str>, space_id: Option<&str>, cx: &mut App) {
    open_then(host, pane, space_id, cx, |_, _, _| {});
}

/// Opens Settings as [`open`] does, then runs `then` in it once GPUI has opened it.
pub fn open_then(
    host: &Host,
    pane: Option<&str>,
    space_id: Option<&str>,
    cx: &mut App,
    then: impl FnOnce(&mut SettingsWindow, &mut Window, &mut Context<SettingsWindow>) + 'static,
) {
    // A Settings window that has closed meanwhile leaves `then` for the new one.
    let mut then = Some(then);
    if let Some(handle) = window(cx)
        && handle
            .update(cx, |view, window, cx| {
                if let Some(pane) = pane {
                    view.arrive(pane, space_id, cx);
                }
                window.activate_window();
                cx.notify();
                if let Some(then) = then.take() {
                    then(view, window, cx);
                }
            })
            .is_ok()
    {
        return;
    }
    let registry = cx.default_global::<Registry>();
    if registry.opening {
        let (host, pane, space_id) = (
            host.clone(),
            pane.map(str::to_owned),
            space_id.map(str::to_owned),
        );
        registry.waiting.push(Box::new(move |cx| {
            if let Some(then) = then {
                open_then(&host, pane.as_deref(), space_id.as_deref(), cx, then);
            }
        }));
        return;
    }
    registry.opening = true;
    // Windows.swift openAux: 820 × 640, at least 720 × 480, the traffic lights where macOS puts them.
    let bounds = Bounds::centered(None, size(px(820.), px(640.)), cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(bay_runtime::desktop_text::label("settings.title").into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(720.), px(480.))),
        ..WindowOptions::default()
    };
    let (host_for_view, pane, space_id) = (
        host.clone(),
        pane.map(str::to_owned),
        space_id.map(str::to_owned),
    );
    let opening = bay_platform::open_auxiliary_window(
        cx,
        bay_platform::AuxiliaryWindowKind::Settings,
        options,
        move |window, cx| {
            cx.new(|cx| {
                let mut view = SettingsWindow::new(host_for_view, window, cx);
                if let Some(pane) = pane.as_deref() {
                    view.arrive(pane, space_id.as_deref(), cx);
                }
                view
            })
        },
    );
    cx.spawn(async move |cx| {
        let handle: Option<WindowHandle<SettingsWindow>> = opening.await.ok();
        cx.update(|cx| {
            let waiting = {
                let registry = cx.default_global::<Registry>();
                registry.opening = false;
                registry.window = handle;
                std::mem::take(&mut registry.waiting)
            };
            if let (Some(handle), Some(then)) = (handle, then) {
                let _ = handle.update(cx, then);
            }
            for request in waiting {
                request(cx);
            }
        });
    })
    .detach();
}

/// The development harness reads pane identity and readiness without exposing any field values.
pub fn describe(cx: &App) -> serde_json::Value {
    let view = window(cx).and_then(|handle| handle.read(cx).ok());
    view.map_or(serde_json::Value::Null, |view| {
        let mut out = serde_json::json!({
            "pane": view.nav.pane,
            "ready": view.nav.pane != "privacy" || view.data.blocker.value.is_some(),
            "scrolling": view.scroll_to_mark || view.scroll_animation.is_some(),
            "scrollY": f32::from(view.scroll.offset().y),
            "sheet": view.data.sheet.is_some(),
            "engineSheet": view.engine_sheet.is_some(),
            "engineRule": view.pane_state.engine_rule.is_some(),
            "recording": view.pane_state.recording.is_some(),
            "search": view.search_state(cx),
            "shortcutSearchLength": view.pane_state.shortcut_query.as_ref().map_or(0, |field| field.read(cx).text().len()),
            "spaceNameDraft": view.space_name.as_ref().map(|(_, field)| field.read(cx).text().to_string()),
            "geometry": controls::geometry(),
            "motion": motion_probe::describe(),
        });
        if let Some(out) = out.as_object_mut() {
            view.host.describe(view, out);
        }
        out
    })
}

/// Opens a searched setting through the same navigation and scroll path as the Settings search.
pub fn dev(request: &serde_json::Value, host: &Host, cx: &mut App) {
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
        let nextdns = kind == "dnsNextdns";
        open_then(host, Some("privacy"), None, cx, move |view, window, cx| {
            // The pane's data settles first: a pane drawn for the first time forgets any sheet set before.
            view.data.follow("privacy");
            panes::open_dns_sheet(view, nextdns, String::new(), window, cx);
        });
        return;
    }
    if request.get("sheet").and_then(serde_json::Value::as_str) == Some("whatsSent") {
        open_then(host, Some("privacy"), None, cx, |view, _, cx| {
            view.data.follow("privacy");
            view.data.sheet = Some(panes::data::Sheet::WhatsSent);
            cx.notify();
        });
        return;
    }
    if let Some(query) = request["search"].as_str() {
        let query = query.to_owned();
        open_then(host, None, None, cx, move |view, _, cx| {
            view.dev_search(query, cx)
        });
        return;
    }
    let setting = request["setting"].as_str().and_then(Setting::from_id);
    if let Some(setting) = setting {
        open_then(host, None, None, cx, move |view, _, cx| {
            view.go_found(Found::Setting(setting), cx)
        });
    }
}

impl SettingsWindow {
    fn follow_blocker(cx: &mut Context<Self>) {
        use futures::StreamExt;
        let (to, mut changes) = futures::channel::mpsc::unbounded::<bool>();
        bay_platform::services::subscribe("settings", move |name, _| {
            if name == "settings.blockerChanged" {
                let _ = to.unbounded_send(true);
            } else if name == "settings.colorsChanged" {
                let _ = to.unbounded_send(false);
            }
        });
        bay_platform::services::call("settings.watch", &serde_json::json!({}), |_| ());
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

    fn new(host: Host, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let layout_timing = host.observe_settings_frames(window, cx);
        cx.on_release(|view, cx| {
            view.give_up_search(cx);
            view.host.clone().closing(view, cx);
        })
        .detach();
        window.set_hover_suppression_on_keyboard(false);
        // The app's appearance lands on the window after the setting changes; GPUI doesn't redraw for it on its own.
        window
            .observe_window_appearance(|window, _| window.refresh())
            .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() {
                // The person may have changed access in System Settings or installed an extension.
                view.pane_state.asked_passkeys = false;
                view.data.password_autofill.reset();
                bay_platform::desktop::forget_status();
                cx.notify();
            }
        })
        .detach();
        Self::follow_blocker(cx);
        bay_runtime::settings_panes::set_local_grouping(|n| {
            bay_platform::services::ask("settings.grouped", &serde_json::json!({ "n": n }))
                .as_str()
                .map(str::to_owned)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let search = search::Search::new(cx);
        let awake_field = cx.new(|cx| {
            let mut field = TextInput::new("example.com", cx);
            field.set_accessibility_label("Always keep these sites awake", cx);
            field
        });
        controls::remember_field(&awake_field);
        cx.subscribe(&awake_field, |this: &mut Self, _, _: &TextChanged, cx| {
            this.awake_error = None;
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &awake_field,
            window,
            |this: &mut Self, _, _: &TextSubmitted, _, cx| this.add_awake_site(cx),
        )
        .detach();
        cx.on_focus_lost(window, |this, window, cx| {
            if !this.modal_active {
                window.focus(&this.page_focus, cx);
            }
        })
        .detach();
        use bay_host::HostExt;
        let observing = host.observe_in(window, cx, |_, _, cx| cx.notify());
        let host_for_close = host.clone();
        let settings_for_close = cx.entity().downgrade();
        let id = window.window_handle().window_id();
        let closed = bay_platform::on_auxiliary_window_closed(window, cx, move |cx| {
            let current = self::window(cx);
            if current.is_some_and(|handle| gpui::AnyWindowHandle::from(handle).window_id() == id) {
                let _ =
                    settings_for_close.update(cx, |view, cx| view.host.clone().closing(view, cx));
                cx.default_global::<Registry>().window = None;
                host_for_close.window_closed(cx);
            }
        });
        Self {
            layout_timing,
            _closed: closed,
            _observing: observing,
            host,
            page_focus: cx.focus_handle().tab_stop(false),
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
            icon_grid: None,
            space_reorder: Default::default(),
            chromium_version: None,
            widevine: None,
            asked_engine: false,
            data: Default::default(),
            pane_state: panes::PaneState::default(),
            slots: Default::default(),
        }
    }

    pub fn whats_sent(&mut self, cx: &mut Context<Self>) {
        self.data.follow("privacy");
        self.data.sheet = Some(panes::data::Sheet::WhatsSent);
        cx.notify();
    }

    /// The value of type `T` an app pane keeps in the window, made the first time it's asked for.
    pub fn slot<T: Default + 'static>(&mut self) -> &mut T {
        self.slots
            .entry(std::any::TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut()
            .expect("a slot holds the type it's keyed by")
    }

    /// The value of type `T` an app pane keeps, if it has made one.
    pub fn slot_ref<T: 'static>(&self) -> Option<&T> {
        self.slots
            .get(&std::any::TypeId::of::<T>())
            .and_then(|value| value.downcast_ref())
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
        let field = panes::kit::text_field;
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
        self.host.edit(cx, |b| {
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
            self.host.edit(cx, |b| b.remove_custom_engine(&id));
        }
        self.engine_sheet = None;
        cx.notify();
    }

    /// The details' draft commits on Return or blur (SpaceDetailsPane commitName).
    fn commit_space_name(&mut self, id: &str, field: &Entity<TextInput>, cx: &mut Context<Self>) {
        let name = field.read(cx).text().trim().to_owned();
        if name.is_empty() {
            let previous = self
                .host
                .store(cx)
                .spaces
                .get(id)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            field.update(cx, |field, cx| field.set_text(previous, cx));
        } else {
            self.host.edit(cx, |b| {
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
                .host
                .store(cx)
                .spaces
                .get(&id)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let field = panes::kit::text_field("Name", &name, cx);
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

    /// Scrolls the marked row into view once it has been drawn: 60 points under the top.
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
                // One in the pane's first half view is best seen from the pane's top, under its heading.
                let target = if top <= f32::from(view.size.height) / 2. {
                    0.
                } else {
                    60. - top
                };
                if cx.reduce_motion() {
                    self.scroll.set_offset(point(px(0.), px(target)));
                } else {
                    self.scroll_animation = Some(bay_runtime::settings_panes::scroll::to(
                        f64::from(f32::from(offset.y)),
                        f64::from(target),
                        bay_widgets::clock::now(),
                    ));
                }
                cx.notify();
            }
            None => cx.on_next_frame(window, |_, _, cx| cx.notify()),
        }
    }

    fn animate_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(motion) = self.scroll_animation else {
            return;
        };
        let now = bay_widgets::clock::now();
        self.scroll
            .set_offset(point(px(0.), px(motion.value(now) as f32)));
        if motion.done(now) {
            self.scroll_animation = None;
        } else {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    /// Change… under a space's Icon row: the picker opens there, or closes (Done); a choice is the space's icon.
    pub fn toggle_icon_grid(&mut self, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.icon_grid.take().is_some() {
            return cx.notify();
        }
        let current = self
            .host
            .store(cx)
            .spaces
            .get(space)
            .and_then(|s| s.icon.clone());
        let space_id = space.to_owned();
        let host = self.host.clone();
        let chosen = move |icon: String, cx: &mut App| {
            host.edit(cx, |b| {
                b.update_space(
                    &space_id,
                    bay_state::store::SpacePatch {
                        icon: Some(icon),
                        ..Default::default()
                    },
                )
            });
        };
        let grid = self.host.icon_picker(current, Box::new(chosen), window, cx);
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
        bay_platform::answer(cx, bay_platform::about::engine_info, move |info, cx| {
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
        bay_platform::about::components(move |list| {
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
        let this = cx.weak_entity();
        let done = move |cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.clear = None;
                cx.notify();
            });
        };
        let dialog = self.host.clear_data(space, Box::new(done), cx);
        self.clear = Some(dialog);
        cx.notify();
    }

    fn close_engine_sheet(&mut self, cx: &mut Context<Self>) {
        self.engine_sheet = None;
        cx.notify();
    }

    fn engine_sheet_view(&self, roles: &Roles, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use panes::kit::{self, Kind};
        let sheet = self.engine_sheet.as_ref()?;
        let title = match (&sheet.editing, sheet.preset) {
            (Some(_), _) => "Edit search engine",
            (None, true) => "Customize search shortcut",
            (None, false) => "Add search engine",
        };
        let editing = sheet.editing.is_some();
        let mut body = vec![
            kit::sheet_title(title),
            kit::labelled_field(roles, "Name", &sheet.name),
            kit::labelled(
                roles,
                "Shortcut",
                controls::field_box(roles, &sheet.keyword, None),
                Some(
                    "Enter the shortcut without !. For example, yt works as !yt in DuckDuckGo-style mode.",
                ),
            ),
            kit::labelled_field(roles, "URL with %s in place of the query", &sheet.url),
        ];
        body.extend(sheet.error.as_ref().map(|error| {
            kit::note(error, roles.problem)
                .mt(px(space::ITEM))
                .into_any_element()
        }));
        let delete = editing.then(|| {
            let delete = cx.listener(|this, _, _, cx| this.delete_engine(cx));
            kit::sheet_action(
                "engine-delete",
                "Delete",
                Kind::Destructive,
                true,
                roles,
                delete,
            )
        });
        let cancel = cx.listener(|this, _, _, cx| this.close_engine_sheet(cx));
        let save = cx.listener(|this, _, _, cx| this.save_engine(cx));
        let done = if editing { "Save" } else { "Add" };
        body.push(kit::buttons(
            delete.into_iter().collect(),
            vec![
                kit::sheet_action("engine-cancel", "Cancel", Kind::Normal, true, roles, cancel),
                kit::sheet_action("engine-save", done, Kind::Main, true, roles, save),
            ],
        ));
        let panel = kit::sheet_panel("engine-sheet", "search-engine", 440., roles, body);
        Some(kit::sheet_over(
            "engine-sheet",
            roles,
            panel,
            |this, _| this.engine_sheet = None,
            cx,
        ))
    }

    pub(crate) fn theme(&self, window: &Window, cx: &App) -> Theme {
        let look = bay_theme::LookInputs {
            contrast: bay_platform::a11y::increase_contrast(),
            app_dark: matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ),
            ..Default::default()
        };
        bay_theme::theme_for(&bay_theme::theme_key(
            self.host.store(cx),
            None,
            None,
            &look,
        ))
    }

    /// A row menu opened Shortcuts. Start recording after the pane change resets its fields.
    pub fn assign_pin_shortcut(&mut self, id: String, cx: &mut Context<Self>) {
        self.pane_state.assign_pin = Some(id);
        self.pane_state.shortcut_query = None;
        self.pane_state.shortcut_filter = Default::default();
        cx.notify();
    }

    /// Where a link from outside Settings leads.
    fn arrive(&mut self, pane: &str, space: Option<&str>, cx: &mut Context<Self>) {
        match moved(pane).map(Found::Setting) {
            Some(found) if self.offers(found, cx) => self.go_found(found, cx),
            _ => {
                if space.is_some() && matches!(pane, "passwords" | "autofill") {
                    self.data.space.remove(pane);
                    self.data.sheet = None;
                    self.rendered_pane.clear();
                }
                self.nav.go(pane, space);
                self.pane_state.recording = None;
                self.forget_mark();
            }
        }
    }

    /// To a section, or a page one of its rows opens.
    pub fn go(&mut self, pane: &str, cx: &mut Context<Self>) {
        // Passwords and Addresses and cards keep the space they were opened for.
        let space = matches!(pane, "passwords" | "autofill")
            .then(|| self.nav.space_id.clone())
            .flatten();
        self.nav.go(pane, space.as_deref());
        self.pane_state.recording = None;
        self.forget_mark();
        cx.notify();
    }

    /// Keep awake › Add (AwakeSites add): the site as the setting keeps it, once.
    fn add_awake_site(&mut self, cx: &mut Context<Self>) {
        let input = self.awake_field.read(cx).text().to_owned();
        let Some(site) = awake_sites::site_of(&input) else {
            self.awake_error = Some("Enter a site, like example.com.".to_owned());
            return cx.notify();
        };
        self.host.edit(cx, |b| awake_sites::add(b, &site));
        self.awake_field.update(cx, |f, cx| f.set_text("", cx));
        self.awake_error = None;
        cx.notify();
    }

    fn sidebar(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = theme.roles(Ground::Page);
        let (field, results) = self.search_view(&roles, cx);
        let list = div()
            .id("settings-sidebar")
            .flex_1()
            .overflow_y_scroll()
            .px(px(space::ITEM))
            .pt(px(space::ITEM))
            .pb(px(space::BLOCK));
        div()
            .w(px(if bay_runtime::desktop_text::language() == "en" {
                SIDEBAR_WIDTH
            } else {
                290.
            }))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(ink(roles.group))
            .border_r(px(1.))
            .border_color(ink(roles.separator))
            .child(
                div()
                    .mt(px(TOOLBAR_HEIGHT))
                    .px(px(space::ITEM))
                    .child(field),
            )
            .child(match results {
                Some(results) => list.child(results),
                None => list.child(self.section_list(&roles, cx)),
            })
    }

    /// The sections, the shown page's selected.
    fn section_list(&self, roles: &Roles, cx: &mut Context<Self>) -> gpui::AnyElement {
        let shown = self.nav.page().section().id;
        div()
            .flex()
            .flex_col()
            .gap(px(space::HAIR))
            .children(SECTIONS.map(|section| {
                let id = section.id;
                ui::MenuRow::new(id, section.display_title(), roles)
                    .role(gpui::Role::Button)
                    .lead(section_tile(section))
                    .selected(id == shown)
                    .on_click(cx.listener(move |this, _, _, cx| this.go(id, cx)))
            }))
            .into_any_element()
    }

    /// Where the window is, under the toolbar's height: the page's title, after the way back up to what it opened from.
    fn trail(&self, roles: &Roles, cx: &mut Context<Self>) -> gpui::Div {
        let page = self.nav.page();
        let store = self.host.store(cx);
        let space = self
            .nav
            .space_id
            .as_ref()
            .filter(|_| page.id == "spaces")
            .and_then(|space| store.spaces.get(space))
            .map(|space| space.name.clone());
        let mut above = Vec::new();
        if !page.is_section() {
            above.push(page.section());
        }
        let detail = space.or_else(|| self.data.extension_name(page.id));
        if detail.is_some() {
            above.push(page);
        }
        let title = detail.unwrap_or_else(|| page.display_title().to_owned());
        // A name's button has this much each side of it, so the first starts where a section's title does and every
        // mark sits midway between two names.
        let room = px(ui::ButtonSize::Small.padding());
        let deep = !above.is_empty();
        div()
            .min_w_0()
            .flex()
            .items_center()
            .when(deep, |d| d.ml(-room))
            .children(above.into_iter().flat_map(|up| {
                let to = ui::Button::new(
                    gpui::SharedString::from(format!("settings-up-{}", up.id)),
                    up.display_title(),
                    roles,
                )
                .kind(ui::ButtonKind::Plain)
                .size(ui::ButtonSize::Small)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.data.extension = None;
                    this.go(up.id, cx);
                }));
                let mark = Icon::new("chevron.right")
                    .size(TextRole::Badge.size())
                    .weight(600)
                    .color(ink(roles.text_faint));
                [
                    div().flex_none().child(to).into_any_element(),
                    div().flex_none().child(mark).into_any_element(),
                ]
            }))
            .child(
                ui::text(TextRole::PanelTitle, roles.text, title)
                    .when(deep, |d| d.ml(room))
                    .min_w_0()
                    .truncate(),
            )
    }

    fn can_turn_back(&self) -> bool {
        self.data.extension_name(&self.nav.pane).is_some() || self.nav.can_go_back()
    }

    /// Back to the page before, or from an extension's details to the list they opened from.
    fn turn_back(&mut self, cx: &mut Context<Self>) {
        if self.data.extension_name(&self.nav.pane).is_some() {
            self.data.extension = None;
        } else {
            self.nav.go_back();
        }
        self.forget_mark();
        cx.notify();
    }

    fn turn_forward(&mut self, cx: &mut Context<Self>) {
        self.nav.go_forward();
        self.forget_mark();
        cx.notify();
    }

    /// The browser's own keys for Back and Forward turn Settings' pages. True when it's one of them.
    fn turn_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let modifiers = keystroke.modifiers;
        let (held, back, forward) = if cfg!(target_os = "macos") {
            (gpui::Modifiers::command(), "[", "]")
        } else {
            (gpui::Modifiers::alt(), "left", "right")
        };
        if modifiers != held {
            return false;
        }
        match keystroke.key.as_str() {
            key if key == back => self.turn_back(cx),
            key if key == forward => self.turn_forward(cx),
            _ => return false,
        }
        true
    }

    fn back_forward(&self, roles: &Roles, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .gap(px(space::HAIR))
            .child(
                IconButton::new(
                    "settings-back",
                    "chevron.left",
                    bay_runtime::desktop_text::label("pageMenu.back"),
                    roles,
                )
                .disabled(!self.can_turn_back())
                .on_click(cx.listener(|this, _, _, cx| this.turn_back(cx))),
            )
            .child(
                IconButton::new(
                    "settings-forward",
                    "chevron.right",
                    bay_runtime::desktop_text::label("pageMenu.forward"),
                    roles,
                )
                .disabled(!self.nav.can_go_forward())
                .on_click(cx.listener(|this, _, _, cx| this.turn_forward(cx))),
            )
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut timing = self.layout_timing.begin();
        let pane_key = format!("{}:{:?}", self.nav.pane, self.nav.space_id);
        if self.rendered_pane != pane_key {
            self.space_reorder.cancel_on_exit(bay_widgets::clock::now());
            self.rendered_pane = pane_key;
            bay_platform::desktop::forget_status();
            self.scroll_animation = None;
            self.pane_state.recording = None;
            self.pane_state.asked_passkeys = false;
            self.pane_state.shortcut_query = None;
            self.pane_state.shortcut_filter = Default::default();
            self.pane_state.featured_pin = None;
            self.pane_state.shortcut_error = None;
            if self.nav.pane != "shortcuts" {
                self.pane_state.assign_pin = None;
            }
            self.pane_state.hovered_field = None;
            self.awake_field
                .update(cx, |field, cx| field.set_text("", cx));
            self.awake_error = None;
            self.data.password_search = None;
            self.data.import_status.clear();
            self.data.export_status.clear();
            self.data.extension_link = None;
        }
        let spaces = &self.host.store(cx).spaces;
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
        self.host.pane_shown(&self.nav.pane);
        self.follow_search(cx);
        controls::forget_geometry();
        let theme = self.theme(window, cx);
        bay_widgets::theme_tooltips(&theme, window, cx);
        let fonts = bay_theme::window_fonts(self.host.store(cx), None);
        bay_widgets::fonts::follow(&fonts, window, cx);
        let roles = theme.roles(Ground::Page);
        ui::style_field(self.search.field(), &roles, cx);
        let query = self
            .pane_state
            .shortcut_query
            .as_ref()
            .or(self.data.password_search.as_ref())
            .map(|field| field.read(cx).text().to_owned())
            .unwrap_or_default();
        let position = cx.default_global::<Registry>().positions.get(
            &self.rendered_pane,
            (self.pane_state.shortcut_filter.id(), query),
        );
        self.scroll = position.handle().clone();
        self.follow_space_name(window, cx);
        self.fade_mark(window, cx);
        self.follow_mark(window, cx);
        self.animate_scroll(window, cx);
        motion_probe::record(
            "settings-scroll",
            f32::from(self.scroll.offset().y),
            0,
            cx.reduce_motion(),
        );
        self.ask_engine(cx);
        let panel = theme.roles(Ground::Panel);
        let data_sheet = panes::data::sheet(self, &panel, cx);
        let needed = self.needed_view(&roles, cx);
        let body = timing.content(|| panes::pane(self, &roles, cx));
        controls::style_fields(&roles, cx);
        let drag_listeners = panes::space_drag_events(self, window, cx);
        let sheet = self.engine_sheet_view(&panel, cx);
        let pane_sheet = panes::pane_sheet(self, &panel, window, cx);
        let dialog = self.host.clone().dialog(cx);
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
        let caption_buttons = bay_platform::caption::render_buttons(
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
            .bg(color(theme.page_color()))
            .text_color(ink(roles.text))
            .line_height(px(TextRole::Body.line()))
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
                } else if !this.modal_active && this.turn_key(&e.keystroke, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                panes::sheet_key(this, e, window, cx)
            }))
            .children(drag_listeners)
            .child(timing.sidebar(|| self.sidebar(&theme, cx)))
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
                            .pr(px(14. + bay_platform::caption::room().right))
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
                                bay_platform::caption::on_titlebar_right_click,
                            )
                            .child(self.back_forward(&roles, cx))
                            .child(self.trail(&roles, cx)),
                    )
                    .children(needed.map(|needed| in_column(vec![needed]).pb(px(space::SMALL))))
                    .child(
                        position
                            .measured("settings-pane", controls::row_tops)
                            .track_focus(&self.page_focus)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .on_scroll(cx.listener(|this, _, _, cx| {
                                this.scroll_animation = None;
                                cx.notify();
                            }))
                            .flex()
                            .flex_col()
                            .items_center()
                            .pb(px(40.))
                            .child(in_column(body)),
                    ),
            )
            .children(caption_buttons)
            .children(modal_layers)
            .children(modal)
    }
}

/// The column a pane's content keeps to, in the middle of a wide window.
fn in_column(content: Vec<gpui::AnyElement>) -> gpui::Div {
    div()
        .flex_none()
        .w_full()
        .max_w(px(640.))
        .px(px(space::PAGE))
        .flex()
        .flex_col()
        .children(content)
}

/// A section's symbol in white on its colour, as the sidebar lists it and a search leads its pages.
fn section_tile(page: Page) -> gpui::Div {
    let look = page.look();
    div()
        .size(px(20.))
        .rounded(px(corner::SMALL))
        .bg(color(look.color))
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(look.icon)
                .size(11.)
                .weight(600)
                .color(gpui::white().into()),
        )
}
