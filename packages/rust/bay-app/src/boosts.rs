//! BoostEditor: a site's live look, CSS and this Mac's optional JavaScript.

use std::collections::HashMap;
use std::{cell::Cell, rc::Rc};

use bay_runtime::boosts::{self as model, Boost};
use bay_theme::Theme;
use bay_widgets::text_input::{TextChanged, TextInput};
use gpui::{AnyElement, App, AppContext, Context, Entity, Global, Window, div, prelude::*, px};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::window::BrowserWindow;

mod view;

#[derive(Default)]
struct Editors(HashMap<String, Entity<Editor>>);
impl Global for Editors {}

struct Editor {
    entity_id: gpui::EntityId,
    shell: Entity<Shell>,
    window: String,
    tab: String,
    id: String,
    css: Entity<TextInput>,
    script: Entity<TextInput>,
    /// Code, in place of the Look (session.view).
    code: bool,
    /// The advanced colour sliders show.
    advanced: bool,
    /// The script changed while on: the page reloads to run it.
    dirty_script: bool,
    picking: Option<String>,
    picker_id: String,
    wheel_bounds: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64() * 1000.)
}

fn boost(id: &str, cx: &App) -> Option<Boost> {
    model::all(&crate::library::state(cx)?.boosts.0)
        .into_iter()
        .find(|b| b.id == id)
}

fn patch(id: &str, patch: Value, cx: &mut App) {
    let now = now_ms();
    crate::library::change_boosts(cx, |d| model::patch(&mut d.0, id, &patch, now));
}

pub fn available(url: &str) -> bool {
    model::for_url(url).is_some() && crate::app::data_dir().is_some()
}

/// Opens the selected Boost, or creates the site's first one. A fresh request always creates one.
pub fn open(
    shell: &Entity<Shell>,
    window_id: &str,
    boost_id: Option<&str>,
    fresh: bool,
    cx: &mut App,
) {
    crate::library::start(cx);
    if let Some(message) = crate::library::state(cx).and_then(|s| s.boosts_error.clone()) {
        crate::toast::show(
            cx,
            window_id,
            crate::toast::Toast::plain("Couldn't Open Boosts").message(message),
        );
        return;
    }
    let Some((tab, host)) = ({
        let b = &shell.read(cx).store;
        b.active_tab_id(window_id, None).and_then(|tab| {
            available(b.shown_address(&tab))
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
                .find(|b| b.host == host && boost_id.is_none_or(|id| b.id == id))
        })
        .filter(|_| !fresh);
    let selected = found.or_else(|| {
        let id = format!("boost-{}", crate::easel::fresh_id());
        let b = model::new_boost(&id, &host, now_ms(), "My Boost")?;
        crate::library::change_boosts(cx, |d| {
            model::put(&mut d.0, &b);
            d.set_on(true);
            true
        });
        Some(b)
    });
    let Some(selected) = selected else { return };
    crate::site::close(&tab, cx);
    let editor = cx.new(|cx| Editor::new(shell.clone(), window_id, &tab, &selected, cx));
    cx.default_global::<Editors>()
        .0
        .insert(window_id.to_owned(), editor);
    cx.refresh_windows();
}

/// The editor over its tab's page (TabPageCard's BoostEditor): at the top right, 10 from the edges.
pub fn overlay(view: &BrowserWindow, tab_id: &str, cx: &App) -> Option<AnyElement> {
    let editor = cx.try_global::<Editors>()?.0.get(&view.id)?;
    let e = editor.read(cx);
    (e.tab == tab_id && e.valid(cx)).then(|| {
        div()
            .absolute()
            .top(px(10.))
            .right(px(10.))
            .bottom(px(10.))
            .child(editor.clone())
            .into_any_element()
    })
}

/// Keeps each shown page's palette and winning colour transform with its space, including newly remounted pages.
pub fn follow(view: &BrowserWindow, theme: &Theme, cx: &mut App) {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};

    thread_local! {
        static APPLIED: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
    }

    let stale = cx
        .try_global::<Editors>()
        .and_then(|s| s.0.get(&view.id))
        .is_some_and(|e| !e.read(cx).valid(cx));
    if stale {
        close(&view.id, cx);
    }
    let shell = view.shell.read(cx);
    let Some(library) = crate::library::state(cx) else {
        return;
    };
    let shown = shell.shown_tabs(&view.id);
    if shown.is_empty() {
        return;
    }
    let space_colors = shell
        .store
        .windows
        .get(&view.id)
        .and_then(|w| shell.store.spaces.get(&w.space_id))
        .and_then(|s| s.theme.as_ref().and_then(Option::as_ref))
        .map(|t| t.colors.as_slice());
    let colors_slice = space_colors.unwrap_or(&theme.window_tint);
    let fingerprint = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        theme.panel.hash(&mut h);
        theme.card.hash(&mut h);
        theme.text_primary.hash(&mut h);
        theme.text_secondary.hash(&mut h);
        theme.text_tertiary.hash(&mut h);
        theme.accent.hash(&mut h);
        theme.row_hover.hash(&mut h);
        colors_slice.hash(&mut h);
        fn hash_value(v: &Value, h: &mut impl Hasher) {
            std::mem::discriminant(v).hash(h);
            match v {
                Value::Null => {}
                Value::Bool(b) => b.hash(h),
                Value::Number(n) => {
                    if let Some(u) = n.as_u64() {
                        u.hash(h);
                    } else if let Some(i) = n.as_i64() {
                        i.hash(h);
                    } else if let Some(f) = n.as_f64() {
                        f.to_bits().hash(h);
                    }
                }
                Value::String(s) => s.hash(h),
                Value::Array(a) => {
                    a.len().hash(h);
                    for item in a {
                        hash_value(item, h);
                    }
                }
                Value::Object(m) => {
                    m.len().hash(h);
                    for (k, val) in m {
                        k.hash(h);
                        hash_value(val, h);
                    }
                }
            }
        }
        library.boosts.0.len().hash(&mut h);
        for (k, v) in &library.boosts.0 {
            k.hash(&mut h);
            hash_value(v, &mut h);
        }
        h.finish()
    };
    let mut needs_apply = false;
    for tab in &shown {
        if let Some(live) = shell.live(tab)
            && APPLIED.with_borrow(|m| m.get(&live.token()) != Some(&fingerprint))
        {
            needs_apply = true;
            break;
        }
    }
    if !needs_apply {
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
        colors: colors_slice.to_vec(),
    };
    let style = model::tab_style(&palette, &library.boosts.0).to_string();
    APPLIED.with_borrow_mut(|m| {
        if m.len() > 256 {
            m.clear();
        }
        for tab in &shown {
            if let Some(live) = shell.live(tab) {
                let token = live.token();
                if m.get(&token) != Some(&fingerprint) {
                    crate::platform::boosts::set_boost_style(live.page(), &style);
                    m.insert(token, fingerprint);
                }
            }
        }
    });
}

fn close(window: &str, cx: &mut App) {
    if let Some(editor) = cx.default_global::<Editors>().0.remove(window) {
        let e = editor.read(cx);
        e.shell
            .read(cx)
            .evaluate_in(&e.tab, &model::picker::picker(None, None), |_| {});
    }
    cx.refresh_windows();
}

pub fn escape(shell: &Shell, tab: &str, cx: &mut App) -> bool {
    let window = cx.try_global::<Editors>().and_then(|s| {
        s.0.iter()
            .find(|(_, e)| e.read(cx).tab == tab)
            .map(|(w, _)| w.clone())
    });
    let Some(window) = window else { return false };
    cx.default_global::<Editors>().0.remove(&window);
    shell.evaluate_in(tab, &model::picker::picker(None, None), |_| {});
    cx.refresh_windows();
    true
}

/// Navigations retire the picker document; another host also retires its editor session.
pub fn page_event(shell: &Shell, tab: &str, name: &str, payload: &Value, cx: &mut App) {
    if name != "navigation" {
        return;
    }
    let editor = cx
        .try_global::<Editors>()
        .and_then(|s| s.0.values().find(|e| e.read(cx).tab == tab).cloned());
    let Some(editor) = editor else { return };
    let e = editor.read(cx);
    let url = payload["url"]
        .as_str()
        .unwrap_or_else(|| shell.store.shown_address(tab));
    let valid =
        crate::library::state(cx).is_some_and(|s| model::editor_matches(&s.boosts.0, &e.id, url));
    let window = e.window.clone();
    if !valid {
        cx.default_global::<Editors>().0.remove(&window);
        shell.evaluate_in(tab, &model::picker::picker(None, None), |_| {});
        cx.refresh_windows();
    } else if payload["isLoading"] == true {
        editor.update(cx, |e, cx| {
            e.picking = None;
            e.picker_id = crate::easel::fresh_id();
            cx.notify();
        });
        shell.evaluate_in(tab, &model::picker::picker(None, None), |_| {});
    }
}

/// Page picker messages are accepted only from the editor's tab and current picker generation.
pub fn page_message(shell: &Shell, tab: &str, payload: &Value, cx: &mut App) {
    if payload["kind"] != "boost" {
        return;
    }
    let data = payload["data"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or_else(|| payload["data"].clone());
    let editor = cx
        .try_global::<Editors>()
        .and_then(|s| s.0.values().find(|e| e.read(cx).tab == tab).cloned());
    let Some(editor) = editor else { return };
    editor.update(cx, |e, cx| {
        let allowed = crate::library::state(cx).is_some_and(|s| {
            model::picker_message_allowed(
                &s.boosts.0,
                &e.id,
                shell.store.shown_address(tab),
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
                Some("zap") => {
                    let mut zaps = b.zaps;
                    if !zaps.contains(&selector) {
                        zaps.push(selector);
                    }
                    patch(&e.id, json!({"zaps":zaps}), cx);
                }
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
        } else if data["type"] == "done" || data["type"] == "cancel" {
            e.picking = None;
        }
        cx.notify();
    });
}

pub fn export(id: &str, window: &str, cx: &mut App) {
    let Some(boost) = boost(id, cx) else { return };
    let script = crate::library::state(cx)
        .map(|s| model::script(&s.boosts.0, id))
        .unwrap_or_default();
    if script.code.trim().is_empty() {
        save_export(boost, None, window, cx);
        return;
    }
    let mut options = crate::prompts::ConfirmOptions::new(
        "Include its JavaScript?",
        "Anyone who imports the file can choose to run it on the site. Share scripts only with people you trust.",
        "Include",
    ).within(window);
    options.cancel_title = Some("Leave Out".to_owned());
    let window = window.to_owned();
    crate::prompts::confirm(options, cx, move |confirmed, _, cx| {
        save_export(boost, confirmed.then_some(script), &window, cx);
    });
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
    let (tx, rx) = futures::channel::oneshot::channel();
    crate::platform::services::call(
        "sharing.saveText",
        &json!({"name":name,"text":text}),
        move |value| {
            let _ = tx.send(value);
        },
    );
    let window = window.to_owned();
    cx.spawn(async move |cx| {
        if rx.await == Ok(Value::Bool(false)) {
            cx.update(|cx| {
                crate::toast::show(
                    cx,
                    &window,
                    crate::toast::Toast::plain("Couldn't Export the Boost")
                        .message("The file couldn't be saved. Try another folder."),
                )
            });
        }
    })
    .detach();
}

/// Imports one Bay or Zen file. The page can navigate while its file panel is open.
fn import_file(shell: &Entity<Shell>, window: &str, tab: &str, cx: &mut App) {
    let Some(host) = model::for_url(shell.read(cx).store.shown_address(tab)) else {
        return;
    };
    let (shell, window, tab) = (shell.clone(), window.to_owned(), tab.to_owned());
    let (tx, rx) = futures::channel::oneshot::channel();
    crate::platform::services::call(
        "sharing.openText",
        &json!({"extensions":["json"]}),
        move |value| {
            let _ = tx.send(value);
        },
    );
    cx.spawn(async move |cx| {
        if let Ok(Value::String(contents)) = rx.await {
            cx.update(|cx| finish_import(&shell, &window, &tab, &host, &contents, cx));
        }
    })
    .detach();
}

fn finish_import(
    shell: &Entity<Shell>,
    window: &str,
    tab: &str,
    host: &str,
    contents: &str,
    cx: &mut App,
) {
    let id = format!("boost-{}", crate::easel::fresh_id());
    let Some((imported, script)) =
        model::import_boost(contents, &id, host, now_ms(), bay_theme::look::hex_from_hsl)
    else {
        crate::toast::show(
            cx,
            window,
            crate::toast::Toast::plain("Couldn't Import the Boost")
                .message("The file isn't a Boost from Bay or Zen."),
        );
        return;
    };
    crate::library::change_boosts(cx, |d| {
        model::put(&mut d.0, &imported);
        model::set_script(
            &mut d.0,
            &id,
            &json!({"code":script,"enabled":false,"privateWindows":false}),
        );
        true
    });
    let current_host = model::for_url(shell.read(cx).store.shown_address(tab));
    if current_host.as_deref() != Some(imported.host.as_str()) {
        crate::toast::show(
            cx,
            window,
            crate::toast::Toast::plain("Boost Imported").message(format!(
                "It's for {}. Find it in Library › Boosts.",
                imported.host
            )),
        );
        return;
    }
    crate::site::close(tab, cx);
    let editor = cx.new(|cx| Editor::new(shell.clone(), window, tab, &imported, cx));
    cx.default_global::<Editors>()
        .0
        .insert(window.to_owned(), editor);
    if !script.is_empty() {
        crate::toast::show(
            cx,
            window,
            crate::toast::Toast::plain("Boost Imported")
                .message("Its JavaScript is off until you turn it on in Code."),
        );
    }
    cx.refresh_windows();
}

impl Editor {
    fn valid(&self, cx: &App) -> bool {
        let current = cx
            .try_global::<Editors>()
            .and_then(|s| s.0.get(&self.window))
            .is_some_and(|e| e.entity_id() == self.entity_id);
        current
            && crate::library::state(cx).is_some_and(|s| {
                model::editor_matches(
                    &s.boosts.0,
                    &self.id,
                    self.shell.read(cx).store.shown_address(&self.tab),
                )
            })
    }

    fn patch(&self, value: Value, cx: &mut App) {
        if self.valid(cx) {
            patch(&self.id, value, cx);
        }
    }

    fn new(
        shell: Entity<Shell>,
        window: &str,
        tab: &str,
        b: &Boost,
        cx: &mut Context<Self>,
    ) -> Self {
        let css = cx.new(|cx| {
            let mut f = TextInput::new(
                "/* Changes show as you type. */\nbody {\n  background: var(--bay-palette-background);\n}",
                cx,
            );
            f.set_multiline(7, cx);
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
            crate::library::change_boosts(cx, |d| {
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
            shell,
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
            wheel_bounds: Rc::new(Cell::new(None)),
        }
    }

    fn picking(&mut self, mode: &str, cx: &mut Context<Self>) {
        if !self.valid(cx) {
            return;
        }
        self.picking = if self.picking.as_deref() == Some(mode) {
            None
        } else {
            Some(mode.to_owned())
        };
        self.picker_id = crate::easel::fresh_id();
        self.shell.read(cx).evaluate_in(
            &self.tab,
            &model::picker::picker(self.picking.as_deref(), Some(&self.picker_id)),
            |_| {},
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
            crate::prompts::when_confirmed(crate::prompts::ConfirmOptions::new("Run JavaScript in Boosts?", "Scripts can read and change pages on this site, including information you enter. Only run code you trust. Scripts stay on this Mac.", "Allow Scripts").within(&self.window), cx, move |cx| {
                let _ = editor.update(cx, |e, cx| {
                    if !e.valid(cx) { return }
                    crate::library::change_boosts(cx, |d| {
                        d.0.insert("scriptsAcknowledged".into(), json!(true));
                        model::set_script(&mut d.0, &id, &json!({"enabled":true}))
                    });
                });
            });
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = bay_theme::theme_for_rc(&bay_theme::theme_key(
            &self.shell.read(cx).store,
            Some(&self.window),
            None,
            &bay_theme::LookInputs {
                contrast: crate::a11y::increase_contrast(),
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
        for field in [&self.css, &self.script] {
            field.update(cx, |field, cx| {
                field.style(bay_widgets::color(&theme.text_tertiary).into(), 11., cx);
                field.set_metrics(15., 0., cx);
                field.set_ink(
                    bay_widgets::color(&theme.text_primary).into(),
                    bay_widgets::color(&theme.selection).into(),
                    cx,
                );
                field.set_multiline_height(134., 264., cx);
            });
        }
        view::panel(self, &b, &theme, window, cx)
    }
}

/// Dev harness: opens an editor, applies a patch, exports, closes, or returns the current document.
pub fn dev(shell: &Entity<Shell>, args: &Value, cx: &mut App) -> Value {
    let window = args["window"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| shell.read(cx).store.resolve_window_id(None));
    let Some(window) = window else {
        return Value::Null;
    };
    match args["do"].as_str() {
        Some("open") => open(
            shell,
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
                .and_then(|s| s.0.get(&window).cloned());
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
            if let Some(tab) = shell.read(cx).store.active_tab_id(&window, None)
                && let Some(host) = model::for_url(shell.read(cx).store.shown_address(&tab))
            {
                finish_import(
                    shell,
                    &window,
                    &tab,
                    &host,
                    args["contents"].as_str().unwrap_or_default(),
                    cx,
                );
            }
        }
        _ => {}
    }
    json!({"document":crate::library::state(cx).map(|s| &s.boosts.0), "editor":cx.try_global::<Editors>().and_then(|s| s.0.get(&window)).map(|e| e.read(cx).id.clone())})
}

pub fn describe(cx: &App) -> Value {
    let editors: serde_json::Map<String, Value> = cx.try_global::<Editors>().map(|s| s.0.iter().map(|(window, e)| {
        let e = e.read(cx);
        (window.clone(), json!({"id":e.id,"tab":e.tab,"wheel":e.wheel_bounds.get().map(|b| [f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)]),"codeFieldHeights":[f32::from(e.css.read(cx).viewport_height()),f32::from(e.script.read(cx).viewport_height())]}))
    }).collect()).unwrap_or_default();
    json!({"document":crate::library::state(cx).map(|s| &s.boosts.0),"editors":editors})
}
