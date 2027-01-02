//! BoostEditor: a site's live look, CSS and this Mac's optional JavaScript.

use std::collections::HashMap;
use std::{cell::Cell, rc::Rc};

use bay_platform::services::{ServiceParent, Verb};
use bay_runtime::boosts::{self as model, Boost};
use bay_theme::Theme;
use bay_theme::design::{Ground, TextRole, space};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::ink;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Global, Subscription, Window, div, prelude::*, px,
};
use serde_json::{Value, json};

use crate::BoostPages;
use crate::{Host, now_ms};

mod elements;
mod view;

// Keep the tab beside the entity: a menu may replace the editor during its own update.
#[derive(Default)]
struct Editors(HashMap<String, (String, Entity<Editor>)>);
impl Global for Editors {}

struct Editor {
    entity_id: gpui::EntityId,
    host: Host,
    window: String,
    tab: String,
    id: String,
    css: Entity<TextInput>,
    script: Entity<TextInput>,
    /// Code, in place of the Look (session.view).
    code: bool,
    /// The advanced color sliders show.
    advanced: bool,
    /// The script changed while on: the page reloads to run it.
    dirty_script: bool,
    picking: Option<String>,
    picker_id: String,
    review: Option<(String, Option<bool>)>,
    element_undo: Vec<elements::Batch>,
    wheel_bounds: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Writes what was typed when a window closes, which may take this editor with it.
    _window_closed: Subscription,
}

fn boost(id: &str, cx: &App) -> Option<Boost> {
    model::all(&crate::library::state(cx)?.boosts.0)
        .into_iter()
        .find(|b| b.id == id)
}

fn patch(id: &str, patch: Value, cx: &mut App) {
    let now = now_ms();
    crate::library::keep_boost_edit(cx, |d| model::patch(&mut d.0, id, &patch, now));
}

/// Opens the selected Boost, or creates the site's first one. A fresh request always creates one.
pub fn open(host: &Host, window_id: &str, boost_id: Option<&str>, fresh: bool, cx: &mut App) {
    crate::library::start(cx);
    if let Some(message) = crate::library::state(cx).and_then(|s| s.boosts_error.clone()) {
        crate::show(
            cx,
            window_id,
            bay_host::Toast::plain("Couldn’t open Boosts").message(message),
        );
        return;
    }
    let Some((tab, site)) = ({
        let b = host.store(cx);
        b.active_tab_id(window_id, None).and_then(|tab| {
            bay_platform::boosts::available(b.shown_address(&tab))
                .then(|| model::for_url(b.shown_address(&tab)))
                .flatten()
                .map(|host| (tab, host))
        })
    }) else {
        return;
    };
    let found = crate::library::state(cx)
        .and_then(|s| {
            model::all(&s.boosts.0)
                .into_iter()
                .find(|b| b.host == site && boost_id.is_none_or(|id| b.id == id))
        })
        .filter(|_| !fresh);
    let selected = found.or_else(|| {
        let id = format!("boost-{}", crate::easel::fresh_id());
        let b = model::new_boost(&id, &site, now_ms(), "My Boost")?;
        crate::library::try_change_boosts(cx, |d| {
            model::put(&mut d.0, &b);
            d.set_on(true);
            true
        })
        .then_some(b)
    });
    let Some(selected) = selected else { return };
    show(host, window_id, &tab, &selected, cx);
    cx.refresh_windows();
}

/// The editor for `b` over the tab's page, in place of its site controls.
fn show(host: &Host, window: &str, tab: &str, b: &Boost, cx: &mut App) {
    host.close_site(tab, cx);
    if let Some((previous, _)) = cx.default_global::<Editors>().0.remove(window) {
        host.boost_pages(cx)
            .evaluate_picker(&previous, &model::picker::picker(None, None));
        crate::library::flush_boosts(cx);
    }
    let editor = cx.new(|cx| Editor::new(host.clone(), window, tab, b, cx));
    cx.default_global::<Editors>()
        .0
        .insert(window.to_owned(), (tab.to_owned(), editor));
}

/// The editor over its tab's page (TabPageCard's BoostEditor): at the top right, 10 from the edges.
pub fn overlay(window: &str, tab_id: &str, cx: &App) -> Option<AnyElement> {
    let (_, editor) = cx.try_global::<Editors>()?.0.get(window)?;
    let e = editor.read(cx);
    (e.tab == tab_id && e.valid(cx)).then(|| {
        div()
            .absolute()
            .top(px(space::ITEM))
            .right(px(space::ITEM))
            .bottom(px(space::ITEM))
            .child(editor.clone())
            .into_any_element()
    })
}

struct FollowCache {
    _library: Subscription,
    boosts_rev: u64,
    boosts_hash: Option<(u64, u64)>,
    applied: HashMap<u64, u64>,
}
impl Global for FollowCache {}

fn hash_palette(theme: &Theme, colors: &[String], h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    theme.panel.hash(h);
    theme.card.hash(h);
    theme.text_primary.hash(h);
    theme.text_secondary.hash(h);
    theme.text_tertiary.hash(h);
    theme.accent.hash(h);
    theme.row_hover.hash(h);
    colors.hash(h);
}

fn hash_json_value(value: &Value, h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    match value {
        Value::Null => 0u8.hash(h),
        Value::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        Value::Number(n) => {
            2u8.hash(h);
            if let Some(i) = n.as_i64() {
                0u8.hash(h);
                i.hash(h);
            } else if let Some(u) = n.as_u64() {
                1u8.hash(h);
                u.hash(h);
            } else if let Some(f) = n.as_f64() {
                2u8.hash(h);
                f.to_bits().hash(h);
            }
        }
        Value::String(s) => {
            3u8.hash(h);
            s.hash(h);
        }
        Value::Array(arr) => {
            4u8.hash(h);
            arr.len().hash(h);
            for item in arr {
                hash_json_value(item, h);
            }
        }
        Value::Object(map) => {
            5u8.hash(h);
            map.len().hash(h);
            for (k, v) in map {
                k.hash(h);
                hash_json_value(v, h);
            }
        }
    }
}

fn hash_boosts(map: &serde_json::Map<String, Value>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    map.len().hash(&mut h);
    for (k, v) in map {
        k.hash(&mut h);
        hash_json_value(v, &mut h);
    }
    h.finish()
}

/// Keeps each shown page's palette and winning color transform with its space, including newly remounted pages.
pub fn follow(host: &Host, window: &str, theme: &Theme, cx: &mut App) {
    use std::hash::{Hash, Hasher};

    let stale = cx
        .try_global::<Editors>()
        .and_then(|s| s.0.get(window).map(|(_, e)| e))
        .is_some_and(|e| !e.read(cx).valid(cx));
    if stale {
        close(window, cx);
    }

    if crate::library::state(cx).is_none() {
        return;
    }

    if !cx.has_global::<FollowCache>() {
        let _library = cx.observe_global::<crate::library::LibraryState>(|cx| {
            if cx.has_global::<FollowCache>() {
                let cache = cx.global_mut::<FollowCache>();
                cache.boosts_rev = cache.boosts_rev.wrapping_add(1);
            }
        });
        cx.set_global(FollowCache {
            _library,
            boosts_rev: 0,
            boosts_hash: None,
            applied: HashMap::new(),
        });
    }

    let boosts_hash = {
        let cache = cx.global::<FollowCache>();
        match cache.boosts_hash {
            Some((rev, hash)) if rev == cache.boosts_rev => hash,
            _ => {
                let rev = cache.boosts_rev;
                let hash =
                    crate::library::state(cx).map_or(0, |library| hash_boosts(&library.boosts.0));
                cx.global_mut::<FollowCache>().boosts_hash = Some((rev, hash));
                hash
            }
        }
    };

    let (fingerprint, applied_tokens) = {
        let Some(library) = crate::library::state(cx) else {
            return;
        };
        let pages = host.boost_pages(cx);
        let shown = pages.shown_tabs(window);
        if shown.is_empty() {
            return;
        }
        let space_colors = pages
            .browser()
            .windows
            .get(window)
            .and_then(|w| pages.browser().spaces.get(&w.space_id))
            .and_then(|s| s.theme.as_ref().and_then(Option::as_ref))
            .map(|t| t.colors.as_slice());
        let colors = space_colors.unwrap_or(&theme.window_tint);
        let fingerprint = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hash_palette(theme, colors, &mut h);
            boosts_hash.hash(&mut h);
            h.finish()
        };
        let cache = cx.global::<FollowCache>();
        let pending: Vec<(&String, u64)> = shown
            .iter()
            .filter_map(|tab| {
                let token = pages.page_token(tab)?;
                (cache.applied.get(&token) != Some(&fingerprint)).then_some((tab, token))
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        let palette = model::Palette {
            background: theme.panel.clone(),
            background_extra: theme.card.clone(),
            foreground: theme.text_primary.clone(),
            foreground_secondary: theme.text_secondary.clone(),
            foreground_tertiary: theme.text_tertiary.clone(),
            accent: theme.accent.clone(),
            hover: theme.row_hover.clone(),
            colors: colors.to_vec(),
        };
        let style = model::tab_style(&palette, &library.boosts.0).to_string();
        let mut applied_tokens = Vec::with_capacity(pending.len());
        for (tab, token) in pending {
            pages.apply_style(tab, &style);
            elements::apply(pages, tab, pages.browser().shown_address(tab), cx);
            applied_tokens.push(token);
        }
        (fingerprint, applied_tokens)
    };

    let applied = &mut cx.global_mut::<FollowCache>().applied;
    if applied.len() > 256 {
        applied.clear();
    }
    for token in applied_tokens {
        applied.insert(token, fingerprint);
    }
}

pub fn forget_closed(b: &bay_state::Browser, cx: &mut App) {
    if cx.has_global::<Editors>() {
        cx.global_mut::<Editors>()
            .0
            .retain(|w, (tab, _)| b.windows.contains_key(w) && b.tabs.contains_key(tab));
    }
}

/// Takes the window's editor away, what was typed in it written.
fn take_editor(window: &str, cx: &mut App) {
    cx.default_global::<Editors>().0.remove(window);
    crate::library::flush_boosts(cx);
}

/// Closes the editor in `window`. From one of the editor's own listeners, use `Editor::close`.
fn close(window: &str, cx: &mut App) {
    let editor = cx
        .try_global::<Editors>()
        .and_then(|s| s.0.get(window).map(|(_, e)| e))
        .cloned();
    if let Some(editor) = editor {
        editor.update(cx, |e, cx| e.close(cx));
    }
}

/// The editor over a tab's page, if one is open.
fn editor_on(tab: &str, cx: &App) -> Option<Entity<Editor>> {
    cx.try_global::<Editors>().and_then(|s| {
        s.0.values()
            .find(|(id, _)| id == tab)
            .map(|(_, e)| e.clone())
    })
}

/// Closes the editor in `window` over `tab`, its picker gone from the page.
fn close_on(host: &dyn BoostPages, window: &str, tab: &str, cx: &mut App) {
    take_editor(window, cx);
    host.evaluate_picker(tab, &model::picker::picker(None, None));
    cx.refresh_windows();
}

pub fn escape(host: &dyn BoostPages, tab: &str, cx: &mut App) -> bool {
    let Some(editor) = editor_on(tab, cx) else {
        return false;
    };
    let window = editor.read(cx).window.clone();
    close_on(host, &window, tab, cx);
    true
}

/// Navigations retire the picker document; another host also retires its editor session.
pub fn page_event(host: &dyn BoostPages, tab: &str, name: &str, payload: &Value, cx: &mut App) {
    if name != "navigation" {
        return;
    }
    let url = payload["url"]
        .as_str()
        .unwrap_or_else(|| host.browser().shown_address(tab));
    if payload["isLoading"] == false {
        elements::apply(host, tab, url, cx);
    }
    let Some(editor) = editor_on(tab, cx) else {
        return;
    };
    let e = editor.read(cx);
    let valid =
        crate::library::state(cx).is_some_and(|s| model::editor_matches(&s.boosts.0, &e.id, url));
    let window = e.window.clone();
    if !valid {
        close_on(host, &window, tab, cx);
    } else if payload["isLoading"] == true {
        editor.update(cx, |e, cx| {
            e.picking = None;
            e.review = None;
            e.picker_id = crate::easel::fresh_id();
            cx.notify();
        });
        host.evaluate_picker(tab, &model::picker::picker(None, None));
    }
}

/// Page picker messages are accepted only from the editor's tab and current picker generation.
pub fn page_message(host: &dyn BoostPages, tab: &str, payload: &Value, cx: &mut App) {
    if payload["kind"] != "boost" {
        return;
    }
    let data = payload["data"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or_else(|| payload["data"].clone());
    let Some(editor) = editor_on(tab, cx) else {
        return;
    };
    editor.update(cx, |e, cx| {
        let allowed = crate::library::state(cx).is_some_and(|s| {
            model::picker_message_allowed(
                &s.boosts.0,
                &e.id,
                host.browser().shown_address(tab),
                &e.picker_id,
                &data,
            )
        });
        if !allowed {
            return;
        }
        if data["type"] == "select" {
            let Some(selector) = data["selector"].as_str().and_then(model::clean_selector) else {
                return;
            };
            let Some(b) = boost(&e.id, cx) else { return };
            match e.picking.as_deref() {
                Some("zap") => e.picked_elements(host, &b, &data, false, cx),
                Some("layout") => e.picked_elements(host, &b, &data, true, cx),
                Some("focus") => {
                    patch(&e.id, json!({"focus":[selector]}), cx);
                    e.picking = None;
                }
                Some("pick") => {
                    e.add_rule(&selector, cx);
                    e.picking = None;
                }
                _ => {}
            }
        } else if data["type"] == "preview" {
            if let Some((_, shown)) = &mut e.review {
                *shown = data["shown"].as_bool();
            }
        } else if data["type"] == "done" || data["type"] == "cancel" {
            e.picking = None;
        }
        cx.notify();
    });
}

pub(crate) fn export(id: &str, window: &str, cx: &mut App) {
    let Some(boost) = boost(id, cx) else { return };
    let script = crate::library::state(cx)
        .map(|s| model::script(&s.boosts.0, id))
        .unwrap_or_default();
    if script.code.trim().is_empty() {
        save_export(boost, None, window, cx);
        return;
    }
    let mut options = bay_runtime::prompts::dialog::ConfirmOptions::new(
        "Include its JavaScript?",
        "Anyone who imports the file can choose to run it on the site. Share scripts only with people you trust.",
        "Include",
    ).within(window);
    options.cancel_title = Some("Leave Out".to_owned());
    let window = window.to_owned();
    bay_host::host(cx).confirm(
        options,
        cx,
        Box::new(move |confirmed, _, cx| {
            save_export(boost, confirmed.then_some(script), &window, cx);
        }),
    );
}

fn save_export(boost: Boost, script: Option<model::Script>, window: &str, cx: &mut App) {
    let name: String = boost
        .name
        .chars()
        .filter(|c| *c >= ' ' && !"/\\?<>:*|\"".contains(*c))
        .collect();
    let name = name.trim();
    let name = format!("{}.json", if name.is_empty() { "Boost" } else { name });
    let text = model::export_boost(&boost, script.as_ref());
    let saved = ServiceParent::capture(cx, Some(window))
        .answer(Verb::SharingSaveText, json!({"name":name,"text":text}));
    let window = window.to_owned();
    cx.spawn(async move |cx| {
        if saved.await == Value::Bool(false) {
            cx.update(|cx| {
                crate::show(
                    cx,
                    &window,
                    bay_host::Toast::plain("Couldn’t export the Boost")
                        .message("The file couldn’t be saved. Try another folder."),
                )
            });
        }
    })
    .detach();
}

/// Imports one Bay or Zen file. The page can navigate while its file panel is open.
fn import_file(host: &Host, window: &str, tab: &str, cx: &mut App) {
    let Some(site) = model::for_url(host.store(cx).shown_address(tab)) else {
        return;
    };
    let (host, window, tab) = (host.clone(), window.to_owned(), tab.to_owned());
    let picked = ServiceParent::capture(cx, Some(&window))
        .answer(Verb::SharingOpenText, json!({"extensions":["json"]}));
    cx.spawn(async move |cx| {
        if let Value::String(contents) = picked.await {
            cx.update(|cx| finish_import(&host, &window, &tab, &site, &contents, cx));
        }
    })
    .detach();
}

fn finish_import(host: &Host, window: &str, tab: &str, site: &str, contents: &str, cx: &mut App) {
    let id = format!("boost-{}", crate::easel::fresh_id());
    let Some((imported, script)) =
        model::import_boost(contents, &id, site, now_ms(), bay_theme::look::hex_from_hsl)
    else {
        crate::show(
            cx,
            window,
            bay_host::Toast::plain("Couldn’t import the Boost")
                .message("The file isn’t a Boost from Bay or Zen."),
        );
        return;
    };
    let saved = crate::library::try_change_boosts(cx, |d| {
        model::put(&mut d.0, &imported);
        model::set_script(
            &mut d.0,
            &id,
            &json!({"code":script,"enabled":false,"privateWindows":false}),
        );
        true
    });
    if !saved {
        return;
    }
    let current_host = model::for_url(host.store(cx).shown_address(tab));
    if current_host.as_deref() != Some(imported.host.as_str()) {
        crate::show(
            cx,
            window,
            bay_host::Toast::plain("Boost imported").message(format!(
                "It’s for {}. Find it in Library › Boosts.",
                imported.host
            )),
        );
        return;
    }
    show(host, window, tab, &imported, cx);
    if !script.is_empty() {
        crate::show(
            cx,
            window,
            bay_host::Toast::plain("Boost imported")
                .message("Its JavaScript is off until you turn it on in Code."),
        );
    }
    cx.refresh_windows();
}

impl Editor {
    fn valid(&self, cx: &App) -> bool {
        let current = cx
            .try_global::<Editors>()
            .and_then(|s| s.0.get(&self.window).map(|(_, e)| e))
            .is_some_and(|e| e.entity_id() == self.entity_id);
        current
            && crate::library::state(cx).is_some_and(|s| {
                model::editor_matches(
                    &s.boosts.0,
                    &self.id,
                    self.host.store(cx).shown_address(&self.tab),
                )
            })
    }

    /// Closes this editor, its picker gone from the page. Its listeners already hold the entity,
    /// so nothing here may read it from `cx`: GPUI panics on that.
    fn close(&self, cx: &mut App) {
        take_editor(&self.window, cx);
        self.host
            .boost_pages(cx)
            .evaluate_picker(&self.tab, &model::picker::picker(None, None));
        cx.refresh_windows();
    }

    fn patch(&self, value: Value, cx: &mut App) {
        if self.valid(cx) {
            patch(&self.id, value, cx);
        }
    }

    fn new(host: Host, window: &str, tab: &str, b: &Boost, cx: &mut Context<Self>) -> Self {
        let css = cx.new(|cx| {
            let mut f = TextInput::new(
                "/* Changes show as you type. */\nbody {\n  background: var(--bay-palette-background);\n}",
                cx,
            );
            f.set_multiline(7, cx);
            f.set_tab_navigation(true, cx);
            f.set_accessibility_label("CSS", cx);
            f.set_text(b.css.clone(), cx);
            f
        });
        let script_code = crate::library::state(cx)
            .map(|s| model::script(&s.boosts.0, &b.id).code)
            .unwrap_or_default();
        let script = cx.new(|cx| {
            let mut f = TextInput::new(
                "document.querySelectorAll(\"video\").forEach((v) => (v.playbackRate = 1.5));",
                cx,
            );
            f.set_multiline(7, cx);
            f.set_tab_navigation(true, cx);
            f.set_accessibility_label("JavaScript", cx);
            f.set_text(script_code, cx);
            f
        });
        cx.subscribe(&css, |e, f, _: &TextChanged, cx| {
            e.patch(json!({"css":f.read(cx).text()}), cx)
        })
        .detach();
        cx.subscribe(&script, |e, f, _: &TextChanged, cx| {
            if !e.valid(cx) {
                return;
            }
            let text = f.read(cx).text().to_owned();
            let on = crate::library::state(cx)
                .is_some_and(|s| model::script(&s.boosts.0, &e.id).enabled);
            crate::library::keep_boost_edit(cx, |d| {
                model::set_script(&mut d.0, &e.id, &json!({"code":text}))
            });
            if on {
                e.dirty_script = true;
                cx.notify();
            }
        })
        .detach();
        Self {
            entity_id: cx.entity_id(),
            host,
            window: window.to_owned(),
            tab: tab.to_owned(),
            id: b.id.clone(),
            css,
            script,
            code: false,
            advanced: false,
            dirty_script: false,
            picking: None,
            picker_id: String::new(),
            review: None,
            element_undo: Vec::new(),
            wheel_bounds: Rc::new(Cell::new(None)),
            _window_closed: cx.on_window_closed(|cx, _| crate::library::flush_boosts(cx)),
        }
    }

    fn picking(&mut self, mode: &str, cx: &mut Context<Self>) {
        if !self.valid(cx) {
            return;
        }
        self.review = None;
        self.picking = if self.picking.as_deref() == Some(mode) {
            None
        } else {
            Some(mode.to_owned())
        };
        self.picker_id = crate::easel::fresh_id();
        self.host.boost_pages(cx).evaluate_picker(
            &self.tab,
            &model::picker::picker(self.picking.as_deref(), Some(&self.picker_id)),
        );
        cx.notify();
    }

    fn script_toggle(&self, cx: &mut Context<Self>) {
        if !self.valid(cx) {
            return;
        }
        let (on, acknowledged) = crate::library::state(cx)
            .map(|s| {
                (
                    model::script(&s.boosts.0, &self.id).enabled,
                    s.boosts.0.get("scriptsAcknowledged") == Some(&json!(true)),
                )
            })
            .unwrap_or_default();
        let id = self.id.clone();
        if on || acknowledged {
            crate::library::change_boosts(cx, |d| {
                model::set_script(&mut d.0, &id, &json!({"enabled":!on}))
            });
        } else {
            let editor = cx.weak_entity();
            bay_host::host(cx).when_confirmed(bay_runtime::prompts::dialog::ConfirmOptions::new("Run JavaScript in Boosts?", "Scripts can read and change pages on this site, including information you enter. Only run code you trust. Scripts stay on this device.", "Allow Scripts").within(&self.window), cx, Box::new(move |cx| {
                let _ = editor.update(cx, |e, cx| {
                    if !e.valid(cx) { return }
                    crate::library::change_boosts(cx, |d| {
                        d.0.insert("scriptsAcknowledged".into(), json!(true));
                        model::set_script(&mut d.0, &id, &json!({"enabled":true}))
                    });
                });
            }));
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = bay_theme::theme_for_rc(&bay_theme::theme_key(
            self.host.store(cx),
            Some(&self.window),
            None,
            &bay_theme::LookInputs {
                contrast: bay_platform::a11y::increase_contrast(),
                app_dark: matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                ),
                ..Default::default()
            },
        ));
        let Some(b) = boost(&self.id, cx) else {
            return div().into_any_element();
        };
        let roles = theme.roles(Ground::Panel);
        let selection = bay_theme::Rgba {
            a: 0.3,
            ..roles.accent
        };
        let [least, most] = view::CODE_HEIGHT;
        for field in [&self.css, &self.script] {
            field.update(cx, |field, cx| {
                field.style(ink(roles.text_faint).into(), TextRole::Badge.size(), cx);
                field.set_ink(ink(roles.text).into(), ink(selection).into(), cx);
                field.set_metrics(view::CODE_LINE, 0., cx);
                field.set_multiline_height(least, most, cx);
            });
        }
        view::panel(self, &b, &theme, window, cx)
    }
}

/// Dev harness: opens an editor, applies a patch, exports, closes, or returns the current document.
pub fn dev(host: &Host, args: &Value, cx: &mut App) -> Value {
    let window = args["window"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| host.store(cx).resolve_window_id(None));
    let Some(window) = window else {
        return Value::Null;
    };
    match args["do"].as_str() {
        Some("open") => open(
            host,
            &window,
            args["id"].as_str(),
            args["fresh"] == true,
            cx,
        ),
        Some("patch") => {
            if let Some(id) = args["id"].as_str() {
                patch(id, args["patch"].clone(), cx);
            }
        }
        Some("close") => close(&window, cx),
        Some("view") => {
            let editor = cx
                .try_global::<Editors>()
                .and_then(|s| s.0.get(&window).map(|(_, e)| e.clone()));
            if let Some(editor) = editor {
                editor.update(cx, |e, cx| {
                    e.code = args["code"] == true;
                    e.advanced = args["advanced"] == true;
                    cx.notify();
                });
            }
        }
        Some("export") => {
            if let Some(id) = args["id"].as_str() {
                export(id, &window, cx);
            }
        }
        Some("import") => {
            if let Some(tab) = host.store(cx).active_tab_id(&window, None)
                && let Some(site) = model::for_url(host.store(cx).shown_address(&tab))
            {
                finish_import(
                    host,
                    &window,
                    &tab,
                    &site,
                    args["contents"].as_str().unwrap_or_default(),
                    cx,
                );
            }
        }
        _ => {}
    }
    json!({"document":crate::library::state(cx).map(|s| &s.boosts.0), "editor":cx.try_global::<Editors>().and_then(|s| s.0.get(&window)).map(|(_,e)| e.read(cx).id.clone())})
}

pub fn describe(cx: &App) -> Value {
    let editors: serde_json::Map<String, Value> = cx.try_global::<Editors>().map(|s| s.0.iter().map(|(window, (_,e))| {
        let e = e.read(cx);
        (window.clone(), json!({"id":e.id,"tab":e.tab,"wheel":e.wheel_bounds.get().map(|b| [f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)]),"codeFieldHeights":[f32::from(e.css.read(cx).viewport_height()),f32::from(e.script.read(cx).viewport_height())]}))
    }).collect()).unwrap_or_default();
    json!({"document":crate::library::state(cx).map(|s| &s.boosts.0),"editors":editors})
}
