//! The Boost editor's panel (components/boosts/BoostEditor.tsx): its header with the Boost's menu, the Look (color
//! wheel and its buttons, the advanced sliders, fonts, size and case, Zap and Focus) and Code (CSS and JavaScript).

use std::rc::Rc;

use bay_runtime::boosts::editor::{
    case_title, css_with_rule, next_case, next_size, next_spread, reset, shuffled, tile_fonts,
};
use bay_runtime::boosts::{self as model, Boost, BoostColor};
use bay_theme::Theme;
use bay_theme::design::{Depth, Roles, TextRole, corner, space};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    Button, ButtonKind, IconButton, IconButtonSize, MenuRow, Ring, Row, Select, Surface,
    SurfaceRole, Switch, Tile, focus_ring, group, ink, separator, shadow, solid_look,
    surface_presence, text,
};
use bay_widgets::{Icon, MenuItem, NoPreview};
use gpui::{
    AccessibleAction, AnyElement, App, Context, Div, DragMoveEvent, Entity, Focusable, IntoElement,
    MouseButton, Role, SharedString, Window, div, prelude::*, px, relative,
};
use serde_json::json;

use super::{Editor, boost, close, export};

const WIDTH: f32 = 268.;
const PAD: f32 = space::ROW;
const FIELD: f32 = WIDTH - 2. * PAD;
/// The web host's menus end at 1000 items, and two go to the site's font and a separator.
const MAX_FONT_ITEMS: usize = 998;
/// The room code has before its field scrolls, and the least it takes.
pub(super) const CODE_HEIGHT: [f32; 2] = [134., 264.];
/// The height of a line of code.
pub(super) const CODE_LINE: f32 = 15.;

/// A slider's drag, by the color value it moves.
#[derive(Clone)]
struct SliderDrag(&'static str);

/// The panel, as tall as its place over the page's top right allows. It's solid whatever Glass is set to: colors are
/// judged on it.
pub(super) fn panel(
    e: &mut Editor,
    b: &Boost,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let solid = solid_look(SurfaceRole::Popover, theme);
    let r = &solid.roles;
    let shown = surface_presence("boost-editor-shown", solid.role, true, window, cx).unwrap_or(1.);
    let body = if e.code {
        code(e, b, r, window, cx)
    } else {
        look(e, b, r, cx)
    };
    let surface = Surface::new("boost-surface", &solid)
        .shown(shown)
        .child(header(b, r, cx))
        .child(
            div()
                .id("boost-scroll")
                .min_h_0()
                .overflow_y_scroll()
                .px(px(PAD))
                .pb(px(PAD))
                .child(body),
        );
    div()
        .id("boost-editor")
        .role(Role::Dialog)
        .aria_label("Boost editor")
        .w(px(WIDTH))
        .max_h_full()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|e, event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                e.close(cx);
                cx.stop_propagation();
            }
        }))
        .child(surface)
        .into_any_element()
}

// MARK: Header

fn header(b: &Boost, r: &Roles, cx: &mut Context<Editor>) -> Div {
    let id = b.id.clone();
    div()
        .flex_none()
        .flex()
        .items_center()
        .p(px(space::SMALL))
        .gap(px(space::TIGHT))
        .child(
            IconButton::new("boost-close", "xmark", "Close", r)
                .on_click(cx.listener(|e, _, _, cx| e.close(cx))),
        )
        .child(
            div().flex_1().min_w_0().child(
                Select::new("boost-menu", "Boost menu", b.name.clone(), r)
                    .on_click(cx.listener(|e, _, _, cx| e.menu(cx))),
            ),
        )
        .child(
            IconButton::new("boost-shuffle", "dice", "Shuffle", r)
                .on_click(cx.listener(move |e, _, _, cx| e.shuffle(&id, cx))),
        )
}

impl Editor {
    /// The Boost's menu (Header's menu): the site's other Boosts, then what to do with this one.
    fn menu(&mut self, cx: &mut Context<Self>) {
        let Some(b) = boost(&self.id, cx) else { return };
        let others: Vec<Boost> = crate::library::state(cx)
            .map(|s| model::all(&s.boosts.0))
            .unwrap_or_default()
            .into_iter()
            .filter(|o| o.host == b.host)
            .collect();
        let mut items = Vec::new();
        if others.len() > 1 {
            items.extend(others.iter().map(|o| {
                MenuItem::action(format!("boost:{}", o.id), o.name.clone()).checked(o.id == b.id)
            }));
            items.push(MenuItem::separator());
        }
        items.extend([
            MenuItem::action("new", "New Boost for This Site").symbol("plus"),
            MenuItem::action("rename", "Rename Boost…").symbol("pencil"),
            MenuItem::action("shuffle", "Shuffle").symbol("dice"),
            MenuItem::action("reset", "Reset All Edits…").symbol("arrow.counterclockwise"),
            MenuItem::separator(),
            MenuItem::action("export", "Export Boost…").symbol("square.and.arrow.up"),
            MenuItem::action("import", "Import Boost…").symbol("square.and.arrow.down"),
            MenuItem::separator(),
            MenuItem::action("delete", "Delete Boost…").symbol("trash"),
        ]);
        let Some(origin) = self.host.menu_parent(&self.window, cx) else {
            return;
        };
        let this = cx.weak_entity();
        let boost_id = self.id.clone();
        origin.show(items, cx, move |answer, cx| {
            let Ok(choice) = answer else { return };
            let _ = this.update(cx, |this, cx| {
                if this.id != boost_id || !this.valid(cx) {
                    return;
                };
                let Some(choice) = choice else {
                    return;
                };
                let (host, window) = (this.host.clone(), this.window.clone());
                match choice.as_str() {
                    "new" => super::open(&host, &window, None, true, cx),
                    "rename" => {
                        let options = bay_runtime::prompts::dialog::PromptOptions::new("Rename Boost", "Rename")
                            .value(&b.name)
                            .within(&window);
                        let editor = cx.weak_entity();
                        bay_host::host(cx).prompt(options, cx, Box::new(move |name, cx| {
                            if !name.is_empty() {
                                let _ =
                                    editor.update(cx, |e, cx| e.patch(json!({ "name": name }), cx));
                            }
                        }));
                    }
                    "shuffle" => this.shuffle(&b.id, cx),
                    "reset" => {
                        let options = bay_runtime::prompts::dialog::ConfirmOptions::new(
                            &format!("Reset all edits to “{}”?", b.name),
                            "Its colors, font, size, case, zaps and CSS go back to the site’s own.",
                            "Reset",
                        )
                        .destructive()
                        .within(&window);
                        let editor = cx.weak_entity();
                        bay_host::host(cx).when_confirmed(options, cx, Box::new(move |cx| {
                            let _ = editor.update(cx, |e, cx| {
                                let Some(fresh) = boost(&e.id, cx).as_ref().and_then(reset) else {
                                    return;
                                };
                                if let Ok(value) = serde_json::to_value(&fresh) {
                                    if !e.reset_elements(false, cx) {
                                        return;
                                    }
                                    e.patch(value, cx);
                                }
                                e.css.update(cx, |f, cx| f.set_text(String::new(), cx));
                            });
                        }));
                    }
                    "export" => export(&b.id, &window, cx),
                    "import" => super::import_file(&host, &window, &this.tab, cx),
                    "delete" => {
                        let options = bay_runtime::prompts::dialog::ConfirmOptions::new(
                            &format!("Delete “{}”?", b.name),
                            &format!(
                                "{} goes back to how it looks without it, on your other devices too.",
                                b.host
                            ),
                            "Delete",
                        )
                        .destructive()
                        .within(&window);
                        let id = b.id.clone();
                        bay_host::host(cx).when_confirmed(options, cx, Box::new(move |cx| {
                            if crate::library::try_change_boosts(cx, |d| d.delete(&id)) {
                                close(&window, cx);
                            }
                        }));
                    }
                    other => {
                        if let Some(id) = other.strip_prefix("boost:") {
                            super::open(&host, &window, Some(id), false, cx);
                        }
                    }
                }
            });
        });
    }

    fn shuffle(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(b) = boost(id, cx) else { return };
        use std::hash::{BuildHasher, Hasher};
        let mut state = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
            | 1;
        // xorshift64, seeded afresh each time.
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let next = shuffled(&b, &mut random, bay_theme::look::hex_from_hsl);
        self.patch(json!({ "color": next.color, "font": next.font }), cx);
    }

    fn set_color(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut BoostColor)) {
        let Some(b) = boost(&self.id, cx) else { return };
        let mut tint = b.color.unwrap_or_default();
        change(&mut tint);
        self.patch(json!({ "color": tint }), cx);
    }
}

// MARK: Look

fn look(e: &Editor, b: &Boost, r: &Roles, cx: &mut Context<Editor>) -> AnyElement {
    let has = b.color.is_some();
    let current = b.color.clone().unwrap_or_default();
    let edits = super::elements::read(b, cx);
    let script = crate::library::state(cx).map(|s| model::script(&s.boosts.0, &e.id).code);
    let written: Vec<&str> = [
        ("CSS", b.css.as_str()),
        ("JavaScript", script.as_deref().unwrap_or_default()),
    ]
    .into_iter()
    .filter_map(|(name, code)| (!code.trim().is_empty()).then_some(name))
    .collect();
    div()
        .flex()
        .flex_col()
        .gap(px(space::ITEM))
        .child(
            div()
                .relative()
                .child(wheel(e, b, r, cx).when(!has, |d| d.opacity(0.55)))
                .child(
                    div()
                        .absolute()
                        .bottom(px(space::SMALL))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(wheel_buttons(e, b, r, cx)),
                ),
        )
        .when(e.advanced, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::LABEL))
                    .child(slider("contrast", "Contrast", current.contrast, r, cx))
                    .child(slider(
                        "brightness",
                        "Brightness",
                        current.brightness,
                        r,
                        cx,
                    ))
                    .child(slider(
                        "saturation",
                        "Original saturation",
                        current.saturation,
                        r,
                        cx,
                    )),
            )
        })
        .child(fonts(b, r, cx))
        .child(size_and_case(b, r, cx))
        .map(|d| {
            if e.can_edit_elements(cx) {
                element_edits(d, e, &edits, r, cx)
            } else {
                d.child(hint("Open a regular window to save element edits.", r))
            }
        })
        .child(focus_button(e, b, r, cx))
        .child(separator(r))
        .child(group(
            r,
            [Row::new("Code", r)
                .icon(
                    Icon::new("chevron.left.forwardslash.chevron.right")
                        .size(TextRole::Body.size())
                        .color(ink(r.icon)),
                )
                .when(!written.is_empty(), |row| {
                    row.control(text(TextRole::Support, r.text_second, written.join(" · ")))
                })
                .opens()
                .on_click(
                    "boost-code",
                    cx.listener(|e, _, _, cx| {
                        e.code = true;
                        cx.notify();
                    }),
                )
                .into_any_element()],
        ))
        .into_any_element()
}

fn wheel(e: &Editor, b: &Boost, r: &Roles, cx: &mut Context<Editor>) -> gpui::Stateful<Div> {
    let dots = match &b.color {
        Some(t) => vec![t.accent.clone(), model::tint_ends(t).1],
        None => vec![BoostColor::default().accent],
    };
    let height = FIELD * 236. / 268.;
    let view = cx.weak_entity();
    let bounds = e.wheel_bounds.clone();
    bay_widgets::ColorField::new(FIELD, height, dots)
        .geometry(99. * FIELD / 268., 34., 20.)
        .dark(r.dark)
        .on_layout(move |b| bounds.set(Some(b)))
        .on_change(move |accent, _, cx| {
            let _ = view.update(cx, |e, cx| {
                e.set_color(cx, |t| {
                    t.accent.clone_from(accent);
                    t.theme = false;
                })
            });
        })
        .element()
}

/// The buttons over the wheel, on something solid: its dots don't show through, and a click here isn't one on it.
fn wheel_buttons(e: &Editor, b: &Boost, r: &Roles, cx: &mut Context<Editor>) -> Div {
    let has = b.color.is_some();
    let space = b.color.as_ref().is_some_and(|t| t.theme);
    let invert = b.invert;
    let button = |id: &'static str, icon: &'static str, name: &'static str| {
        IconButton::new(id, icon, name, r).size(IconButtonSize::Small)
    };
    let (bulb, invert_name) = if invert {
        ("lightbulb.fill", "Stop Inverting")
    } else {
        ("lightbulb", "Invert")
    };
    let advanced_name = if e.advanced {
        "Hide Color Controls"
    } else {
        "Show Color Controls"
    };
    let space_name = if space {
        "Stop Using Space Colors"
    } else {
        "Use Space Colors"
    };
    div()
        .occlude()
        .p(px(space::HAIR))
        .flex()
        .gap(px(space::HAIR))
        .rounded(px(corner::CONTROL))
        .bg(ink(r.panel))
        .border(px(1.))
        .border_color(ink(r.group_edge))
        .child(
            button("boost-invert", bulb, invert_name)
                .open(invert)
                .on_click(
                    cx.listener(move |e, _, _, cx| e.patch(json!({ "invert": !invert }), cx)),
                ),
        )
        .child(
            button("boost-advanced", "slider.horizontal.3", advanced_name)
                .open(e.advanced)
                .on_click(cx.listener(|e, _, _, cx| {
                    e.advanced = !e.advanced;
                    cx.notify();
                })),
        )
        .child(
            button(
                "boost-second-color",
                "circle.lefthalf.filled",
                "Second Color",
            )
            .disabled(!has)
            .on_click(
                cx.listener(|e, _, _, cx| e.set_color(cx, |t| t.spread = next_spread(t.spread))),
            ),
        )
        .child(
            button("boost-space-colors", "sparkles", space_name)
                .open(space)
                .on_click(cx.listener(move |e, _, _, cx| e.set_color(cx, |t| t.theme = !space))),
        )
        .child(
            button("boost-original-colors", "circle.slash", "Original Colors")
                .disabled(!has)
                .on_click(cx.listener(|e, _, _, cx| e.patch(json!({ "color": null }), cx))),
        )
}

/// The text's size and case: a click takes the next one.
fn size_and_case(b: &Boost, r: &Roles, cx: &mut Context<Editor>) -> Div {
    let (size, case) = (b.size, b.text_case.clone());
    let half = |button: Button| div().flex_1().min_w_0().flex().flex_col().child(button);
    let percent = format!("Size: {}%", (size * 100.).round());
    div()
        .flex()
        .gap(px(space::SMALL))
        .child(half(Button::new("boost-size", percent, r).on_click(
            cx.listener(move |e, _, _, cx| e.patch(json!({ "size": next_size(size) }), cx)),
        )))
        .child(half(
            Button::new("boost-case", format!("Case: {}", case_title(&case)), r).on_click(
                cx.listener(move |e, _, _, cx| {
                    e.patch(json!({ "textCase": next_case(&case) }), cx)
                }),
            ),
        ))
}

/// A button that starts picking elements on the page. While it does, ending it is the main thing to do.
fn pick(id: &'static str, title: &'static str, picking: bool, r: &Roles) -> Button {
    Button::new(id, title, r).kind(if picking {
        ButtonKind::Main
    } else {
        ButtonKind::Normal
    })
}

/// Zap, Move and Resize, and the edits made with them to preview, restore and undo.
fn element_edits(
    column: Div,
    e: &Editor,
    edits: &model::elements::Edits,
    r: &Roles,
    cx: &mut Context<Editor>,
) -> Div {
    let zapping = e.picking.as_deref() == Some("zap");
    let layout = e.picking.as_deref() == Some("layout");
    let any = edits.rules().next().is_some();
    column
        .child(
            pick(
                "boost-zap",
                if zapping { "Done Zapping" } else { "Zap" },
                zapping,
                r,
            )
            .icon("bolt.fill")
            .on_click(cx.listener(|e, _, _, cx| e.picking("zap", cx))),
        )
        .child(
            pick(
                "boost-layout",
                if layout {
                    "Done Editing Layout"
                } else {
                    "Move and Resize"
                },
                layout,
                r,
            )
            .icon("arrow.up.left.and.arrow.down.right")
            .on_click(cx.listener(|e, _, _, cx| e.picking("layout", cx))),
        )
        .when(zapping, |d| {
            d.child(hint("Click an element to hide it. Esc stops.", r))
        })
        .when(layout, |d| {
            d.child(hint(
                "Click an element, drag the handles, then save for this orientation.",
                r,
            ))
        })
        .when(any, |d| {
            let rows = edits
                .rules()
                .enumerate()
                .map(|(index, rule)| edit_row(e, index, rule, r, cx));
            d.child(hint("Select an edit to preview the original.", r))
                .child(div().children(rows))
        })
        .when_some(e.review.as_ref(), |d, (_, shown)| {
            d.child(hint(
                match shown {
                    Some(true) => "Previewing the original on this page.",
                    Some(false) => {
                        "Paused. The page has no single match, or the layout no longer fits."
                    }
                    None => "Checking this page…",
                },
                r,
            ))
            .when(shown.is_some(), |d| {
                let title = if *shown == Some(true) {
                    "Restore Original"
                } else {
                    "Remove Paused Edit"
                };
                d.child(Button::new("boost-restore", title, r).on_click(cx.listener(
                    |e, _, _, cx| {
                        e.restore_element(cx);
                    },
                )))
            })
            .child(
                Button::new("boost-cancel-preview", "Cancel Preview", r)
                    .on_click(cx.listener(|e, _, _, cx| e.review_element(None, cx))),
            )
        })
        .when(!e.element_undo.is_empty(), |d| {
            d.child(
                Button::new("boost-undo-edit", "Undo Element Edit", r)
                    .on_click(cx.listener(|e, _, _, cx| e.undo_element(cx))),
            )
        })
        .when(any, |d| {
            // Undo brings them back, so it isn't a destructive one.
            d.child(
                Button::new("boost-reset-site", "Reset Site Elements", r).on_click(cx.listener(
                    |e, _, _, cx| {
                        e.reset_elements(true, cx);
                    },
                )),
            )
        })
}

fn focus_button(e: &Editor, b: &Boost, r: &Roles, cx: &mut Context<Editor>) -> Button {
    let count = b.focus.len();
    if count > 0 {
        let title = if count == 1 {
            "Unfocus".to_owned()
        } else {
            format!("Unfocus {count} Elements")
        };
        return Button::new("boost-focus", title, r)
            .icon("scope")
            .on_click(cx.listener(|e, _, _, cx| e.patch(json!({ "focus": [] }), cx)));
    }
    let focusing = e.picking.as_deref() == Some("focus");
    let title = if focusing {
        "Click What to Keep"
    } else {
        "Focus"
    };
    pick("boost-focus", title, focusing, r)
        .icon("scope")
        .on_click(cx.listener(|e, _, _, cx| e.picking("focus", cx)))
}

/// Platform-appropriate Boost font tiles: the site's own, then four faces installed by default.
fn boost_tile_fonts() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        tile_fonts()
    } else if cfg!(target_os = "windows") {
        &["", "Georgia", "Segoe UI", "Trebuchet MS", "Consolas"]
    } else {
        &[
            "",
            "DejaVu Serif",
            "DejaVu Sans",
            "Liberation Sans",
            "DejaVu Sans Mono",
        ]
    }
}

/// The fonts' row (Fonts): the site's own and four faces as tiles, the rest in a menu.
fn fonts(b: &Boost, r: &Roles, cx: &mut Context<Editor>) -> Div {
    let shown = boost_tile_fonts();
    let custom = (!b.font.is_empty() && !shown.contains(&b.font.as_str())).then(|| b.font.clone());
    let symbol = |name: &'static str| {
        Icon::new(name)
            .size(TextRole::PanelTitle.size())
            .color(ink(r.text))
            .into_any_element()
    };
    let tiles = shown.iter().map(|&f| {
        let (name, face) = if f.is_empty() {
            ("Site’s Font", symbol("textformat"))
        } else {
            let letters = text(TextRole::PanelTitle, r.text, "Aa").font_family(f);
            (f, letters.into_any_element())
        };
        let id = SharedString::from(format!("boost-font-{f}"));
        let tile = Tile::showing(id, face, name, r)
            .on(b.font == f)
            .on_click(cx.listener(move |e, _, _, cx| e.patch(json!({ "font": f }), cx)));
        font_tile(tile, b.font == f, r)
    });
    let current = b.font.clone();
    let other = custom.is_some();
    let more = Tile::showing(
        "boost-font-more",
        symbol("ellipsis"),
        custom.unwrap_or_else(|| "More Fonts".to_owned()),
        r,
    )
    .on(other)
    .on_click(cx.listener(move |e, _, window, cx| {
        let mut families = cx.text_system().all_font_names();
        families.sort();
        families.dedup();
        families.truncate(MAX_FONT_ITEMS);
        let mut items = vec![
            MenuItem::action("font:", "Site’s Font").checked(current.is_empty()),
            MenuItem::separator(),
        ];
        items.extend(
            families
                .iter()
                .map(|f| MenuItem::action(format!("font:{f}"), f.clone()).checked(current == *f)),
        );
        let this = cx.weak_entity();
        let boost_id = e.id.clone();
        bay_platform::menus::show(window, items, cx, move |answer, cx| {
            let Ok(Some(choice)) = answer else { return };
            if let Some(font) = choice.strip_prefix("font:") {
                let _ = this.update(cx, |e, cx| {
                    if e.id == boost_id && e.valid(cx) {
                        e.patch(json!({ "font": font }), cx);
                    }
                });
            }
        });
    }));
    div()
        .flex()
        .gap(px(space::TIGHT))
        .children(tiles)
        .child(font_tile(more, other, r))
}

/// A font's tile in its row, with an edge round the chosen one.
fn font_tile(tile: Tile, chosen: bool, r: &Roles) -> Div {
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .flex()
        .child(tile)
        .when(chosen, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(corner::CONTROL))
                    .border(px(2.))
                    .border_color(ink(r.accent)),
            )
        })
}

fn edit_row(e: &Editor, index: usize, rule: &str, r: &Roles, cx: &mut Context<Editor>) -> MenuRow {
    let selected = e.review.as_ref().is_some_and(|(shown, _)| shown == rule);
    let label = model::elements::element_rule_label(rule);
    let rule = rule.to_owned();
    MenuRow::new(("boost-edit", index), label, r)
        .role(Role::Button)
        .selected(selected)
        .on_click(
            cx.listener(move |e, _, _, cx| e.review_element((!selected).then(|| rule.clone()), cx)),
        )
}

// MARK: Code

fn code(
    e: &mut Editor,
    b: &Boost,
    r: &Roles,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let script = crate::library::state(cx)
        .map(|s| model::script(&s.boosts.0, &e.id))
        .unwrap_or_default();
    let picking = e.picking.as_deref() == Some("pick");
    let css_focused = e.css.focus_handle(cx).is_focused(window);
    if !css_focused && e.css.read(cx).text() != b.css {
        let css = b.css.clone();
        e.css.update(cx, |f, cx| f.set_text(css, cx));
    }
    let private = script.private_windows;
    let title = |words: &'static str| text(TextRole::Section, r.text, words).flex_1();
    let pick_name = if picking {
        "Stop Picking"
    } else {
        "Pick a Selector"
    };
    div()
        .flex()
        .flex_col()
        .gap(px(space::SMALL))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::TIGHT))
                .child(
                    IconButton::new("boost-back", "chevron.left", "Back", r).on_click(
                        cx.listener(|e, _, _, cx| {
                            e.code = false;
                            cx.notify();
                        }),
                    ),
                )
                .child(title("CSS"))
                .child(
                    IconButton::new("boost-pick", "scope", pick_name, r)
                        .open(picking)
                        .on_click(cx.listener(|e, _, _, cx| e.picking("pick", cx))),
                )
                .child(
                    IconButton::new("boost-inspect", "hammer", "Inspect Element", r).on_click(
                        cx.listener(|e, _, _, cx| {
                            e.host.inspect(&e.window, cx);
                        }),
                    ),
                ),
        )
        .child(code_field(&e.css, r, window, cx))
        .child(hint(
            "Your space’s colors: var(--bay-palette-background), --bay-palette-foreground, --bay-palette-accent and --bay-palette-color0…",
            r,
        ))
        .child(separator(r))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(title("JavaScript"))
                .child(
                    Switch::new("boost-script", "JavaScript", script.enabled, r)
                        .on_click(cx.listener(|e, _, _, cx| e.script_toggle(cx))),
                ),
        )
        .child(hint(
            "It stays on this device and never syncs. It runs once each page’s content has loaded, apart from the page’s own scripts.",
            r,
        ))
        .child(code_field(&e.script, r, window, cx))
        .when(script.enabled, |d| {
            let switch = Switch::new("boost-script-private", "Run in Incognito windows", private, r)
                .on_click(cx.listener(move |e, _, _, cx| {
                    if !e.valid(cx) {
                        return;
                    }
                    let id = e.id.clone();
                    crate::library::change_boosts(cx, |d| {
                        model::set_script(&mut d.0, &id, &json!({ "privateWindows": !private }))
                    });
                }));
            let row = Row::new("Run in Incognito windows", r).control(switch);
            d.child(group(r, [row.into_any_element()]))
        })
        .when(e.dirty_script, |d| {
            d.child(
                Button::new("boost-reload", "Reload to Run", r)
                    .kind(ButtonKind::Main)
                    .icon("arrow.clockwise")
                    .on_click(cx.listener(|e, _, _, cx| {
                        e.dirty_script = false;
                        e.host.tab_command(&e.tab, "reload", cx);
                        cx.notify();
                    })),
            )
        })
        .into_any_element()
}

impl Editor {
    /// The code picker's selector, as a rule at the end of the CSS (onPicked's code branch).
    pub(super) fn add_rule(&mut self, selector: &str, cx: &mut Context<Self>) {
        let Some(b) = boost(&self.id, cx) else { return };
        let css = css_with_rule(&b.css, selector);
        self.patch(json!({ "css": css }), cx);
        self.css.update(cx, |f, cx| f.set_text(css, cx));
        self.code = true;
    }
}

// MARK: Controls

/// A note under a control (Hint).
fn hint(words: &'static str, r: &Roles) -> Div {
    text(TextRole::Support, r.text_second, words)
}

/// The CSS or JavaScript field (CodeField), as a one-line field looks.
fn code_field(field: &Entity<TextInput>, r: &Roles, window: &Window, cx: &App) -> Div {
    let focused = window.is_window_active() && field.focus_handle(cx).is_focused(window);
    let (width, edge) = if focused {
        (2., r.accent)
    } else {
        (1., r.field_edge)
    };
    let [least, most] = CODE_HEIGHT.map(|height| height + 2. * space::SMALL);
    div()
        .relative()
        .min_h(px(least))
        .max_h(px(most))
        .p(px(space::SMALL))
        .rounded(px(corner::CONTROL))
        .bg(ink(r.field))
        .font_family(bay_widgets::tokens::mono_font())
        .text_size(px(TextRole::Badge.size()))
        .line_height(px(CODE_LINE))
        .text_color(ink(r.text))
        .child(field.clone())
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(corner::CONTROL))
                .border(px(width))
                .border_color(ink(edge)),
        )
}

/// How far an arrow key moves a slider.
const SLIDER_STEP: f64 = 0.05;
const KNOB: f32 = 14.;

/// A color value's slider (Slider): its title and percent over a track the pointer and the arrow keys set.
fn slider(
    key: &'static str,
    label: &'static str,
    value: f64,
    r: &Roles,
    cx: &mut Context<Editor>,
) -> Div {
    let set = Rc::new(cx.listener(move |e, value: &f64, _, cx| {
        let v = (*value).clamp(0., 1.);
        e.set_color(cx, |t| match key {
            "contrast" => t.contrast = v,
            "brightness" => t.brightness = v,
            _ => t.saturation = v,
        });
    }));
    let at = value.clamp(0., 1.) as f32;
    let percent = (value * 100.).round();
    let (down, more, less, keys) = (set.clone(), set.clone(), set.clone(), set.clone());
    let track = Rc::new(std::cell::Cell::new(gpui::Bounds::<gpui::Pixels>::default()));
    let placed = track.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(space::HAIR))
        .child(
            div()
                .flex()
                .child(text(TextRole::Support, r.text_second, label).flex_1())
                .child(text(TextRole::Support, r.text_faint, percent.to_string())),
        )
        .child(
            div()
                .id(SharedString::from(format!("boost-slider-{key}")))
                .relative()
                .h(px(space::BLOCK))
                .flex()
                .items_center()
                .role(Role::Slider)
                .aria_label(label)
                .aria_value(format!("{percent} percent"))
                .aria_numeric_value(value)
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(1.)
                .aria_numeric_value_step(SLIDER_STEP)
                .focusable()
                .tab_stop(true)
                .on_focus_visible_paint(focus_ring(Ring::Around(corner::MARK), r))
                .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| {
                    more(&(value + SLIDER_STEP), window, cx);
                })
                .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| {
                    less(&(value - SLIDER_STEP), window, cx);
                })
                .on_key_down(move |event, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let next = match event.keystroke.key.as_str() {
                        "left" | "down" => value - SLIDER_STEP,
                        "right" | "up" => value + SLIDER_STEP,
                        "home" => 0.,
                        "end" => 1.,
                        _ => return,
                    };
                    keys(&next, window, cx);
                    cx.stop_propagation();
                })
                .child(
                    gpui::canvas(move |bounds, _, _| placed.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    let x = along(event.position.x, track.get());
                    down(&x, window, cx);
                })
                .on_drag(SliderDrag(key), |_, _, _, cx| cx.new(|_| NoPreview))
                .on_drag_move::<SliderDrag>(move |event: &DragMoveEvent<SliderDrag>, window, cx| {
                    if event.drag(cx).0 == key {
                        set(&along(event.event.position.x, event.bounds), window, cx);
                    }
                })
                .child(
                    div()
                        .w_full()
                        .h(px(space::TIGHT))
                        .rounded_full()
                        .bg(ink(r.track))
                        .child(
                            div()
                                .w(relative(at))
                                .h_full()
                                .rounded_full()
                                .bg(ink(r.accent)),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px((space::BLOCK - KNOB) / 2.))
                        .left(relative(at))
                        .ml(px(-KNOB / 2.))
                        .size(px(KNOB))
                        .rounded_full()
                        .bg(ink(r.on_accent))
                        .shadow(shadow(Depth::Knob, r.dark)),
                ),
        )
}

/// How far `x` is along a track, from 0 at its start to 1 at its end.
fn along(x: gpui::Pixels, track: gpui::Bounds<gpui::Pixels>) -> f64 {
    f64::from(f32::from(x - track.origin.x) / f32::from(track.size.width).max(1.))
}
