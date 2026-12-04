//! BoostEditor: a site's live look, CSS and this Mac's optional JavaScript.

use std::collections::HashMap;

use bay_runtime::boosts::{self as model, Boost, BoostColor};
use bay_theme::Theme;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{MenuItem, color, show_menu};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, Global, MouseButton, Role,
    SharedString, Window, div, prelude::*, px,
};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::window::BrowserWindow;

#[derive(Default)]
struct Editors(HashMap<String, Entity<Editor>>);
impl Global for Editors {}

struct Editor {
    shell: Entity<Shell>,
    window: String,
    tab: String,
    id: String,
    name: Entity<TextInput>,
    css: Entity<TextInput>,
    script: Entity<TextInput>,
    colors: HashMap<&'static str, Entity<TextInput>>,
    code: bool,
    picking: Option<String>,
    picker_id: String,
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
    model::for_url(url).is_some() && std::env::var_os("BAY_DATA_DIR").is_some()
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
    let editor = cx.new(|cx| Editor::new(shell.clone(), window_id, &tab, &selected, cx));
    cx.default_global::<Editors>()
        .0
        .insert(window_id.to_owned(), editor);
    cx.refresh_windows();
}

pub fn overlay(view: &BrowserWindow, cx: &App) -> Option<AnyElement> {
    let editor = cx.try_global::<Editors>()?.0.get(&view.id)?;
    let tab = &editor.read(cx).tab;
    (view
        .shell
        .read(cx)
        .store
        .active_tab_id(&view.id, None)
        .as_ref()
        == Some(tab))
    .then(|| editor.clone().into_any_element())
}

/// Keeps each shown page's palette and winning colour transform with its space, including newly remounted pages.
pub fn follow(view: &BrowserWindow, theme: &Theme, cx: &mut App) {
    let shell = view.shell.read(cx);
    let Some(library) = crate::library::state(cx) else {
        return;
    };
    let colors = shell
        .store
        .windows
        .get(&view.id)
        .and_then(|w| shell.store.spaces.get(&w.space_id))
        .and_then(|s| s.theme.as_ref().and_then(Option::as_ref))
        .map(|t| t.colors.clone())
        .unwrap_or_else(|| theme.window_tint.to_vec());
    let palette = model::Palette {
        background: theme.panel.clone(),
        background_extra: theme.card.clone(),
        foreground: theme.text_primary.clone(),
        foreground_secondary: theme.text_secondary.clone(),
        foreground_tertiary: theme.text_tertiary.clone(),
        accent: theme.accent.clone(),
        hover: theme.row_hover.clone(),
        colors,
    };
    let style = model::tab_style(&palette, &library.boosts.0).to_string();
    for tab in shell.shown_tabs(&view.id) {
        if let Some(live) = shell.live(&tab) {
            // The engine compares the descriptor, so unchanged renders do not replace any page styles.
            bay_engine::macos::boosts::set_boost_style(live.page(), &style);
        }
    }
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

/// Page picker messages are accepted only from the editor's tab and current picker generation.
pub fn page_message(tab: &str, payload: &Value, cx: &mut App) {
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
        if data["pickerId"] != e.picker_id {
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
                _ => {}
            }
        } else if data["type"] == "done" || data["type"] == "cancel" {
            e.picking = None;
        }
        cx.notify();
    });
}

pub fn export(id: &str, window: &str, cx: &mut App) {
    let result = (|| {
        let b = boost(id, cx).ok_or("Couldn't read this Boost.")?;
        let dir = crate::library::downloads_dir().ok_or("Couldn't write to Downloads.")?;
        std::fs::create_dir_all(&dir).map_err(|_| "Couldn't write to Downloads.")?;
        let path = crate::library::free_path(&dir, &b.name, "bay-boost");
        std::fs::write(&path, model::export_boost(&b, None))
            .map_err(|_| "Couldn't write the Boost.")?;
        Ok::<_, &str>(())
    })();
    crate::toast::show(
        cx,
        window,
        match result {
            Ok(()) => crate::toast::Toast::plain("Boost Exported")
                .message("Saved to Downloads. JavaScript stays on this Mac."),
            Err(e) => crate::toast::Toast::plain("Couldn't Export Boost").message(e),
        },
    );
}

impl Editor {
    fn new(
        shell: Entity<Shell>,
        window: &str,
        tab: &str,
        b: &Boost,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            let mut f = TextInput::new("My Boost", cx);
            f.set_text(b.name.clone(), cx);
            f
        });
        let css = cx.new(|cx| {
            let mut f = TextInput::new("CSS", cx);
            f.set_multiline(7, cx);
            f.set_text(b.css.clone(), cx);
            f
        });
        let mut colors = HashMap::new();
        let current =
            serde_json::to_value(b.color.clone().unwrap_or_default()).unwrap_or(Value::Null);
        for key in ["accent", "spread", "contrast", "brightness", "saturation"] {
            let value = current[key]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| current[key].to_string());
            let field = cx.new(|cx| {
                let mut f = TextInput::new(key, cx);
                f.set_text(value, cx);
                f
            });
            cx.subscribe(&field, move |e, field, _: &TextChanged, cx| {
                let text = field.read(cx).text().to_owned();
                let Some(b) = boost(&e.id, cx) else { return };
                let mut color =
                    serde_json::to_value(b.color.unwrap_or_default()).unwrap_or(Value::Null);
                if key == "accent" {
                    if !model::hex(&text) {
                        return;
                    }
                    color[key] = json!(text);
                    color["theme"] = json!(false);
                } else {
                    let Some(value) = text.parse::<f64>().ok().filter(|n| n.is_finite()) else {
                        return;
                    };
                    color[key] = json!(value);
                }
                patch(&e.id, json!({"color":color}), cx);
            })
            .detach();
            colors.insert(key, field);
        }
        let script_code = crate::library::state(cx)
            .map(|s| model::script(&s.boosts.0, &b.id).code)
            .unwrap_or_default();
        let script = cx.new(|cx| {
            let mut f = TextInput::new("JavaScript runs on this Mac only", cx);
            f.set_multiline(7, cx);
            f.set_text(script_code, cx);
            f
        });
        cx.subscribe(&name, |e, f, _: &TextChanged, cx| {
            patch(&e.id, json!({"name":f.read(cx).text()}), cx)
        })
        .detach();
        cx.subscribe(&css, |e, f, _: &TextChanged, cx| {
            patch(&e.id, json!({"css":f.read(cx).text()}), cx)
        })
        .detach();
        cx.subscribe(&script, |e, f, _: &TextChanged, cx| {
            let text = f.read(cx).text().to_owned();
            crate::library::change_boosts(cx, |d| {
                model::set_script(&mut d.0, &e.id, &json!({"code":text}))
            });
        })
        .detach();
        Self {
            shell,
            window: window.to_owned(),
            tab: tab.to_owned(),
            id: b.id.clone(),
            name,
            css,
            script,
            colors,
            code: false,
            picking: None,
            picker_id: String::new(),
        }
    }

    fn picking(&mut self, mode: &str, cx: &mut Context<Self>) {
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
            crate::prompts::when_confirmed(crate::prompts::ConfirmOptions::new("Run JavaScript in Boosts?", "Scripts can read and change pages on this site, including information you enter. Only run code you trust. Scripts stay on this Mac.", "Allow Scripts").within(&self.window), cx, move |cx| {
                crate::library::change_boosts(cx, |d| {
                    d.0.insert("scriptsAcknowledged".into(), json!(true));
                    model::set_script(&mut d.0, &id, &json!({"enabled":true}))
                });
            });
        }
    }
}

fn button(id: &str, title: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.to_owned()))
        .px(px(9.))
        .py(px(7.))
        .rounded(px(7.))
        .bg(color(&theme.toolbar_hover))
        .hover(|d| d.opacity(0.8))
        .text_size(px(12.))
        .role(Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .child(SharedString::from(title.to_owned()))
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = bay_theme::theme_for(&bay_theme::theme_key(
            &self.shell.read(cx).store,
            Some(&self.window),
            None,
            &bay_theme::LookInputs {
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
        let id = self.id.clone();
        let mut body = div().flex().flex_col().gap(px(10.));
        if self.code {
            let script = crate::library::state(cx)
                .map(|s| model::script(&s.boosts.0, &self.id))
                .unwrap_or_default();
            body = body
                .child("CSS")
                .child(self.css.clone())
                .child("JavaScript")
                .child(self.script.clone())
                .child(
                    button(
                        "boost-script",
                        if script.enabled {
                            "Turn Off JavaScript"
                        } else {
                            "Enable JavaScript…"
                        },
                        &theme,
                    )
                    .on_click(cx.listener(|e, _, _, cx| e.script_toggle(cx))),
                )
                .child(
                    button(
                        "boost-script-private",
                        if script.private_windows {
                            "Private Windows: On"
                        } else {
                            "Private Windows: Off"
                        },
                        &theme,
                    )
                    .on_click(cx.listener(move |e, _, _, cx| {
                        crate::library::change_boosts(cx, |d| {
                            model::set_script(
                                &mut d.0,
                                &e.id,
                                &json!({"privateWindows":!script.private_windows}),
                            )
                        })
                    })),
                );
        } else {
            body = body.child(div().flex().gap(px(7.)).children(["#4F7BE8", "#EF5DA8", "#38A57D", "#E6A141"].iter().map(|hex| {
                let (id, hex) = (id.clone(), *hex);
                div().id(SharedString::from(format!("boost-color-{hex}"))).size(px(40.)).rounded_full().bg(color(hex)).role(Role::Button).aria_label(SharedString::from(format!("Colour {hex}"))).on_click(move |_, _, cx| patch(&id, json!({"color":BoostColor {accent:hex.into(),..Default::default()}}), cx))
            })));
            for (key, title, value) in [
                ("invert", "Invert", b.invert),
                ("color", "Original Colours", b.color.is_none()),
            ] {
                let id = id.clone();
                body = body.child(
                    button(
                        &format!("boost-{key}"),
                        &format!("{title}{}", if value { " ✓" } else { "" }),
                        &theme,
                    )
                    .on_click(move |_, _, cx| {
                        patch(
                            &id,
                            if key == "invert" {
                                json!({"invert":!value})
                            } else {
                                json!({"color":null})
                            },
                            cx,
                        )
                    }),
                );
            }
            let tint = b.color.clone().unwrap_or_default();
            let current = serde_json::to_value(&tint).unwrap_or(Value::Null);
            for (key, label) in [
                ("accent", "Accent"),
                ("spread", "Second colour angle"),
                ("contrast", "Contrast"),
                ("brightness", "Brightness"),
                ("saturation", "Original saturation"),
            ] {
                if let Some(field) = self.colors.get(key) {
                    if !field.focus_handle(cx).is_focused(window) {
                        let text = current[key]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| current[key].to_string());
                        field.update(cx, |f, cx| {
                            if f.text() != text {
                                f.set_text(text, cx);
                            }
                        });
                    }
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(SharedString::from(label))
                            .child(div().w(px(82.)).child(field.clone())),
                    );
                }
            }
            body = body.child(
                button(
                    "boost-space-colors",
                    if tint.theme {
                        "Space Colours ✓"
                    } else {
                        "Space Colours"
                    },
                    &theme,
                )
                .on_click(cx.listener(move |e, _, _, cx| {
                    let mut color = tint.clone();
                    color.theme = !color.theme;
                    patch(&e.id, json!({"color":color}), cx);
                })),
            );
            body = body.child(
                button(
                    "boost-font",
                    &format!(
                        "Font: {}",
                        if b.font.is_empty() {
                            "Website's Font"
                        } else {
                            &b.font
                        }
                    ),
                    &theme,
                )
                .on_click(cx.listener(|e, _, _, cx| {
                    let items: Vec<_> = model::FONTS
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            MenuItem::action(
                                i.to_string(),
                                if f.is_empty() { "Website's Font" } else { f },
                            )
                        })
                        .collect();
                    if let Some(i) = show_menu(&items)
                        .and_then(|s| s.parse::<usize>().ok())
                        .and_then(|i| model::FONTS.get(i))
                    {
                        patch(&e.id, json!({"font":i}), cx);
                    }
                })),
            );
            let size = b.size;
            body = body.child(
                button(
                    "boost-size",
                    &format!("Size: {}%", (size * 100.).round()),
                    &theme,
                )
                .on_click(cx.listener(move |e, _, _, cx| {
                    let at = model::SIZES
                        .iter()
                        .position(|s| (*s - size).abs() < 0.01)
                        .unwrap_or(0);
                    patch(
                        &e.id,
                        json!({"size":model::SIZES[(at+1)%model::SIZES.len()]}),
                        cx,
                    );
                })),
            );
            let cases = ["none", "capitalize", "uppercase", "lowercase"];
            let at = cases.iter().position(|s| *s == b.text_case).unwrap_or(0);
            body = body
                .child(
                    button("boost-case", &format!("Case: {}", b.text_case), &theme).on_click(
                        cx.listener(move |e, _, _, cx| {
                            patch(&e.id, json!({"textCase":cases[(at+1)%cases.len()]}), cx)
                        }),
                    ),
                )
                .child(
                    button(
                        "boost-zap",
                        if self.picking.as_deref() == Some("zap") {
                            "Done Zapping"
                        } else {
                            "Zap"
                        },
                        &theme,
                    )
                    .on_click(cx.listener(|e, _, _, cx| e.picking("zap", cx))),
                )
                .child(
                    button(
                        "boost-focus",
                        if b.focus.is_empty() {
                            "Focus"
                        } else {
                            "Unfocus"
                        },
                        &theme,
                    )
                    .on_click(cx.listener(move |e, _, _, cx| {
                        if b.focus.is_empty() {
                            e.picking("focus", cx)
                        } else {
                            patch(&e.id, json!({"focus":[]}), cx)
                        }
                    })),
                );
            for selector in b.zaps {
                let id = id.clone();
                body = body.child(
                    button(
                        &format!("boost-zap-{selector}"),
                        &format!("× {selector}"),
                        &theme,
                    )
                    .on_click(move |_, _, cx| {
                        if let Some(mut b) = boost(&id, cx) {
                            b.zaps.retain(|s| *s != selector);
                            patch(&id, json!({"zaps":b.zaps}), cx);
                        }
                    }),
                );
            }
        }
        let height = (f32::from(window.viewport_size().height) - 110.).max(150.);
        div()
            .id("boost-editor")
            .absolute()
            .top(px(70.))
            .right(px(20.))
            .w(px(268.))
            .max_h(px(height))
            .rounded(px(16.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(color(&theme.panel_border))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_color(color(&theme.text_primary))
            .text_size(px(12.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|e, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    close(&e.window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div().flex().gap(px(6.)).child(self.name.clone()).child(
                    button("boost-close", "×", &theme)
                        .on_click(cx.listener(|e, _, _, cx| close(&e.window, cx))),
                ),
            )
            .child(
                div()
                    .id("boost-scroll")
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .child(body),
            )
            .child(
                div()
                    .flex()
                    .gap(px(7.))
                    .child(
                        button(
                            "boost-view",
                            if self.code { "Look" } else { "Code" },
                            &theme,
                        )
                        .on_click(cx.listener(|e, _, _, cx| {
                            e.code = !e.code;
                            cx.notify();
                        })),
                    )
                    .child(
                        button("boost-export", "Export Boost…", &theme)
                            .on_click(cx.listener(|e, _, _, cx| export(&e.id, &e.window, cx))),
                    ),
            )
            .into_any_element()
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
        Some("export") => {
            if let Some(id) = args["id"].as_str() {
                export(id, &window, cx);
            }
        }
        _ => {}
    }
    json!({"document":crate::library::state(cx).map(|s| &s.boosts.0), "editor":cx.try_global::<Editors>().and_then(|s| s.0.get(&window)).map(|e| e.read(cx).id.clone())})
}
