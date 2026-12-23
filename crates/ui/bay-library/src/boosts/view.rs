//! The Boost editor's panel (components/boosts/BoostEditor.tsx): its header with the Boost's menu, the Look (colour
//! wheel and its buttons, the advanced sliders, fonts, size and case, Zap and Focus) and Code (CSS and JavaScript).

use std::rc::Rc;

use bay_runtime::boosts::editor::{
    case_title, css_with_rule, next_case, next_size, next_spread, reset, shuffled, tile_fonts,
};
use bay_runtime::boosts::{self as model, Boost, BoostColor};
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, Context, DragMoveEvent, Focusable, FontWeight, IntoElement, MouseButton,
    SharedString, Window, div, prelude::*, px, relative,
};
use serde_json::json;

use super::{Editor, boost, close, export};

const WIDTH: f32 = 268.;
const PAD: f32 = 12.;
const FIELD: f32 = WIDTH - 2. * PAD;
/// Arc's blue for what's on.
const ON: &str = "#3478F6";
/// The web host's menus end at 1000 items, and two go to the site's font and a separator.
const MAX_FONT_ITEMS: usize = 998;

/// A slider's drag, by the colour value it moves.
#[derive(Clone)]
struct SliderDrag(&'static str);
struct DragPreview;
impl gpui::Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The panel, as tall as its place over the page's top right allows.
pub(super) fn panel(
    e: &mut Editor,
    b: &Boost,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let body = if e.code {
        code(e, b, theme, window, cx)
    } else {
        look(e, b, theme, cx)
    };
    div()
        .id("boost-editor")
        .line_height(relative(1.2))
        .w(px(WIDTH))
        .max_h_full()
        .flex()
        .flex_col()
        .rounded(px(16.))
        .bg(color(&theme.panel))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
            offset: gpui::point(px(0.), px(8.)),
            blur_radius: px(22.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|e, event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                close(&e.window, cx);
                cx.stop_propagation();
            }
        }))
        .child(header(b, theme, cx))
        .child(
            div()
                .id("boost-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(PAD))
                .pb(px(PAD))
                .child(body),
        )
        .into_any_element()
}

// MARK: Header

fn header(b: &Boost, theme: &Theme, cx: &mut Context<Editor>) -> AnyElement {
    let hover = color(&theme.toolbar_hover);
    let id = b.id.clone();
    div()
        .flex()
        .items_center()
        .px(px(8.))
        .pt(px(8.))
        .pb(px(6.))
        .gap(px(2.))
        .child(
            bay_widgets::controls::icon_button(
                "boost-close",
                "xmark",
                12.,
                26.,
                7.,
                "Close (Esc)",
                theme,
            )
            .on_click(cx.listener(|e, _, _, cx| close(&e.window, cx))),
        )
        .child(
            div()
                .id("boost-menu")
                .flex_1()
                .h(px(26.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .hover(move |d| d.bg(hover))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(format!("{}, Boost menu", b.name)))
                .on_click(cx.listener(|e, _, _, cx| e.menu(cx)))
                .child(symbol(
                    "paintbrush.pointed.fill",
                    11.,
                    14.,
                    color(&theme.text_secondary),
                ))
                .child(
                    div()
                        .max_w(px(150.))
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(b.name.clone())),
                )
                .child(symbol(
                    "chevron.down",
                    9.,
                    12.,
                    color(&theme.text_secondary),
                )),
        )
        .child(
            bay_widgets::controls::icon_button(
                "boost-shuffle",
                "dice",
                13.,
                26.,
                7.,
                "Shuffle",
                theme,
            )
            .on_click(cx.listener(move |e, _, _, cx| e.shuffle(&id, cx))),
        )
        .into_any_element()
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
                            "Its colours, font, size, case, zaps and CSS go back to the site's own.",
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
                                "{} goes back to how it looks without it, on your other computers too.",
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

fn look(e: &Editor, b: &Boost, theme: &Theme, cx: &mut Context<Editor>) -> AnyElement {
    let tint = b.color.clone();
    let dots = match &tint {
        Some(t) => vec![t.accent.clone(), model::tint_ends(t).1],
        None => vec![BoostColor::default().accent],
    };
    let height = FIELD * 236. / 268.;
    let view = cx.weak_entity();
    let bounds = e.wheel_bounds.clone();
    let wheel = bay_widgets::ColorField::new(FIELD, height, dots)
        .geometry(99. * FIELD / 268., 34., 20.)
        .dark(theme.dark)
        .on_layout(move |b| bounds.set(Some(b)))
        .on_change(move |accent, _, cx| {
            let _ = view.update(cx, |e, cx| {
                e.set_color(cx, |t| {
                    t.accent.clone_from(accent);
                    t.theme = false;
                })
            });
        })
        .element();
    let has = tint.is_some();
    let space = tint.as_ref().is_some_and(|t| t.theme);
    let buttons =
        div()
            .absolute()
            .bottom(px(8.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .gap(px(4.))
            .child(
                field_button(
                    "boost-invert",
                    if b.invert {
                        "lightbulb.fill"
                    } else {
                        "lightbulb"
                    },
                    "Invert",
                    b.invert,
                    false,
                    theme,
                )
                .on_click(cx.listener({
                    let invert = b.invert;
                    move |e, _, _, cx| e.patch(json!({ "invert": !invert }), cx)
                })),
            )
            .child(
                field_button(
                    "boost-advanced",
                    "slider.horizontal.3",
                    "Advanced Colour Controls",
                    e.advanced,
                    false,
                    theme,
                )
                .on_click(cx.listener(|e, _, _, cx| {
                    e.advanced = !e.advanced;
                    cx.notify();
                })),
            )
            .child(
                field_button(
                    "boost-second-color",
                    "circle.lefthalf.filled",
                    "Second Colour",
                    false,
                    !has,
                    theme,
                )
                .when(has, |d| {
                    d.on_click(cx.listener(|e, _, _, cx| {
                        e.set_color(cx, |t| t.spread = next_spread(t.spread))
                    }))
                }),
            )
            .child(
                field_button(
                    "boost-space-colors",
                    "sparkles",
                    "Space Colours",
                    space,
                    false,
                    theme,
                )
                .on_click(cx.listener(move |e, _, _, cx| e.set_color(cx, |t| t.theme = !space))),
            )
            .child(
                field_button(
                    "boost-original-colors",
                    "circle.slash",
                    "Original Colours",
                    false,
                    !has,
                    theme,
                )
                .when(has, |d| {
                    d.on_click(cx.listener(|e, _, _, cx| e.patch(json!({ "color": null }), cx)))
                }),
            );
    let current = tint.clone().unwrap_or_default();
    let zapping = e.picking.as_deref() == Some("zap");
    let focusing = e.picking.as_deref() == Some("focus");
    let size = b.size;
    let case = b.text_case.clone();
    let edits = super::elements::read(b, cx);
    let zap_count = edits.rules().count();
    let layout = e.picking.as_deref() == Some("layout");
    let editable = e.can_edit_elements(cx);
    let focus_count = b.focus.len();
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .relative()
                .when(!has, |d| d.opacity(0.55))
                .child(wheel)
                .child(buttons),
        )
        .when(e.advanced, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(slider("contrast", "Contrast", current.contrast, theme, cx))
                    .child(slider(
                        "brightness",
                        "Brightness",
                        current.brightness,
                        theme,
                        cx,
                    ))
                    .child(slider(
                        "saturation",
                        "Original Saturation",
                        current.saturation,
                        theme,
                        cx,
                    )),
            )
        })
        .child(fonts(b, theme, cx))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    big_button(
                        "boost-size",
                        None,
                        "Size",
                        Some(format!("{}%", (size * 100.).round())),
                        (size - 1.).abs() > f64::EPSILON,
                        ON,
                        theme,
                    )
                    .flex_1()
                    .on_click(cx.listener(move |e, _, _, cx| {
                        e.patch(json!({ "size": next_size(size) }), cx)
                    })),
                )
                .child(
                    big_button(
                        "boost-case",
                        None,
                        "Case",
                        Some(case_title(&case).to_owned()),
                        case != "none",
                        ON,
                        theme,
                    )
                    .flex_1()
                    .on_click(cx.listener(move |e, _, _, cx| {
                        e.patch(json!({ "textCase": next_case(&case) }), cx)
                    })),
                ),
        )
        .when(!editable, |d| {
            d.child(hint("Open a regular window to save element edits.", theme))
        })
        .when(editable, |d| {
            d.child(
                big_button(
                    "boost-zap",
                    Some("bolt.fill"),
                    if zapping { "Done Zapping" } else { "Zap" },
                    None,
                    zapping,
                    "#FF5F57",
                    theme,
                )
                .on_click(cx.listener(|e, _, _, cx| e.picking("zap", cx))),
            )
            .child(
                big_button(
                    "boost-layout",
                    None,
                    if layout {
                        "Done Editing Layout"
                    } else {
                        "Move and Resize"
                    },
                    None,
                    layout,
                    ON,
                    theme,
                )
                .on_click(cx.listener(|e, _, _, cx| e.picking("layout", cx))),
            )
            .when(zapping, |d| {
                d.child(hint("Click an element to hide it. Esc stops.", theme))
            })
            .when(layout, |d| {
                d.child(hint(
                    "Click an element, drag the handles, then save for this orientation.",
                    theme,
                ))
            })
            .when(zap_count > 0, |d| {
                d.child(hint("Select an edit to preview the original.", theme))
                    .children(
                        edits
                            .rules()
                            .enumerate()
                            .map(|(index, rule)| edit_row(e, index, rule, theme, cx)),
                    )
            })
            .when_some(e.review.as_ref(), |d, (_, shown)| {
                d.child(hint(
                    match shown {
                        Some(true) => "Previewing the original on this page.",
                        Some(false) => "Paused. No unique match or the layout no longer fits.",
                        None => "Checking this page…",
                    },
                    theme,
                ))
                .when(shown.is_some(), |d| {
                    d.child(
                        big_button(
                            "boost-restore",
                            None,
                            if *shown == Some(true) {
                                "Restore Original"
                            } else {
                                "Remove Paused Edit"
                            },
                            None,
                            false,
                            ON,
                            theme,
                        )
                        .on_click(cx.listener(|e, _, _, cx| e.restore_element(cx))),
                    )
                })
                .child(
                    big_button(
                        "boost-cancel-preview",
                        None,
                        "Cancel Preview",
                        None,
                        false,
                        ON,
                        theme,
                    )
                    .on_click(cx.listener(|e, _, _, cx| e.review_element(None, cx))),
                )
            })
            .when(!e.element_undo.is_empty(), |d| {
                d.child(
                    big_button(
                        "boost-undo-edit",
                        None,
                        "Undo Element Edit",
                        None,
                        false,
                        ON,
                        theme,
                    )
                    .on_click(cx.listener(|e, _, _, cx| e.undo_element(cx))),
                )
            })
            .when(zap_count > 0, |d| {
                d.child(
                    big_button(
                        "boost-reset-site",
                        None,
                        "Reset Site Elements",
                        None,
                        false,
                        ON,
                        theme,
                    )
                    .on_click(cx.listener(|e, _, _, cx| {
                        e.reset_elements(true, cx);
                    })),
                )
            })
        })
        .child(if focus_count > 0 {
            big_button(
                "boost-focus",
                Some("scope"),
                "Unfocus",
                Some(focus_count.to_string()),
                true,
                ON,
                theme,
            )
            .on_click(cx.listener(|e, _, _, cx| e.patch(json!({ "focus": [] }), cx)))
        } else {
            big_button(
                "boost-focus",
                Some("scope"),
                if focusing {
                    "Click What to Keep"
                } else {
                    "Focus"
                },
                None,
                focusing,
                ON,
                theme,
            )
            .on_click(cx.listener(|e, _, _, cx| e.picking("focus", cx)))
        })
        .child(div().h(px(0.5)).bg(color(&theme.divider)))
        .child(
            big_button(
                "boost-code",
                Some("chevron.left.forwardslash.chevron.right"),
                "Code",
                (!b.css.trim().is_empty()).then(|| "CSS".to_owned()),
                false,
                ON,
                theme,
            )
            .on_click(cx.listener(|e, _, _, cx| {
                e.code = true;
                cx.notify();
            })),
        )
        .into_any_element()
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
fn fonts(b: &Boost, theme: &Theme, cx: &mut Context<Editor>) -> AnyElement {
    let shown = boost_tile_fonts();
    let custom = (!b.font.is_empty() && !shown.contains(&b.font.as_str())).then(|| b.font.clone());
    let tiles = shown.iter().map(|f| {
        let on = b.font == *f;
        let ink = if on {
            gpui::Rgba::from(gpui::white())
        } else {
            color(&theme.text_primary)
        };
        let content = if f.is_empty() {
            symbol("textformat", 13., 18., ink).into_any_element()
        } else {
            div()
                .font_family(SharedString::from(*f))
                .text_size(px(15.))
                .text_color(ink)
                .child("Aa")
                .into_any_element()
        };
        tile(
            SharedString::from(format!("boost-font-{f}")),
            if f.is_empty() { "Site's Font" } else { f },
            on,
            theme,
        )
        .on_click(cx.listener(move |e, _, _, cx| e.patch(json!({ "font": f }), cx)))
        .child(content)
        .into_any_element()
    });
    let current = b.font.clone();
    let more_tip = custom.clone().unwrap_or_else(|| "More Fonts".to_owned());
    let ink = if custom.is_some() {
        gpui::Rgba::from(gpui::white())
    } else {
        color(&theme.text_primary)
    };
    div()
        .flex()
        .gap(px(5.))
        .children(tiles)
        .child(
            tile("boost-font-more".into(), &more_tip, custom.is_some(), theme)
                .on_click(cx.listener(move |e, _, window, cx| {
                    let mut families = cx.text_system().all_font_names();
                    families.sort();
                    families.dedup();
                    families.truncate(MAX_FONT_ITEMS);
                    let mut items = vec![
                        MenuItem::action("font:", "Site's Font").checked(current.is_empty()),
                        MenuItem::separator(),
                    ];
                    items.extend(families.iter().map(|f| {
                        MenuItem::action(format!("font:{f}"), f.clone()).checked(current == *f)
                    }));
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
                }))
                .child(symbol("ellipsis", 13., 18., ink)),
        )
        .into_any_element()
}

fn edit_row(
    e: &Editor,
    index: usize,
    rule: &str,
    theme: &Theme,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let selected = e.review.as_ref().is_some_and(|(r, _)| r == rule);
    let label = model::elements::element_rule_label(rule);
    let rule = rule.to_owned();
    let hover = color(&theme.row_hover);
    div()
        .id(("boost-edit", index))
        .flex()
        .items_center()
        .h(px(28.))
        .px(px(8.))
        .rounded(px(7.))
        .hover(move |d| d.bg(hover))
        .when(selected, |d| d.bg(hover))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(format!("Preview {label}")))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .text_color(color(&theme.text_primary))
                .child(label),
        )
        .on_click(
            cx.listener(move |e, _, _, cx| e.review_element((!selected).then(|| rule.clone()), cx)),
        )
        .into_any_element()
}

// MARK: Code

fn code(
    e: &mut Editor,
    b: &Boost,
    theme: &Theme,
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
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    bay_widgets::controls::icon_button("boost-back", "chevron.left", 12., 26., 7., "Back", theme)
                        .on_click(cx.listener(|e, _, _, cx| {
                            e.code = false;
                            cx.notify();
                        })),
                )
                .child(title("CSS", theme))
                .child(
                    pick_button(picking, theme)
                        .on_click(cx.listener(|e, _, _, cx| e.picking("pick", cx))),
                )
                .child(
                    bay_widgets::controls::icon_button(
                        "boost-inspect",
                        "hammer",
                        13.,
                        26.,
                        7.,
                        "Inspect Element",
                        theme,
                    )
                    .on_click(cx.listener(|e, _, _, cx| {
                        e.host.inspect(&e.window, cx);
                    })),
                ),
        )
        .child(code_field(e.css.clone().into_any_element(), theme))
        .child(hint(
            "Your space's colours: var(--bay-palette-background), --bay-palette-foreground, --bay-palette-accent and --bay-palette-color0…",
            theme,
        ))
        .child(div().my(px(4.)).h(px(0.5)).bg(color(&theme.divider)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(title("JavaScript", theme))
                .child(
                    bay_widgets::popover::toggle("boost-script", script.enabled, theme)
                        .on_click(cx.listener(|e, _, _, cx| e.script_toggle(cx))),
                ),
        )
        .child(hint(
            "Only on this Mac, and never synced. It runs once each page's content has loaded, in its own world beside the page's scripts.",
            theme,
        ))
        .child(code_field(e.script.clone().into_any_element(), theme))
        .when(script.enabled, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(color(&theme.text_primary))
                            .child("Run in private windows"),
                    )
                    .child(
                        bay_widgets::popover::toggle("boost-script-private", private, theme)
                            .on_click(cx.listener(move |e, _, _, cx| {
                                if !e.valid(cx) {
                                    return;
                                }
                                let id = e.id.clone();
                                crate::library::change_boosts(cx, |d| {
                                    model::set_script(
                                        &mut d.0,
                                        &id,
                                        &json!({ "privateWindows": !private }),
                                    )
                                });
                            })),
                    ),
            )
        })
        .when(e.dirty_script, |d| {
            d.child(
                big_button(
                    "boost-reload",
                    Some("arrow.clockwise"),
                    "Reload to Run",
                    None,
                    false,
                    ON,
                    theme,
                )
                .on_click(cx.listener(|e, _, _, cx| {
                    e.dirty_script = false;
                    e.host.tab_command(&e.tab, "reload", cx);
                    cx.notify();
                })),
            )
        })
        .into_any_element()
}

/// Pick a Selector: the accent's ink while picking.
fn pick_button(picking: bool, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let (hover, pressed) = (color(&theme.toolbar_hover), color(&theme.toolbar_pressed));
    let tip = if picking {
        "Stop Picking"
    } else {
        "Pick a Selector"
    };
    div()
        .id("boost-pick")
        .tooltip(bay_widgets::tooltip(tip))
        .flex_none()
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .role(gpui::Role::Button)
        .aria_label(tip)
        .child(Icon::new("scope").size(13.).color(color(if picking {
            &theme.accent
        } else {
            &theme.icon
        })))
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

fn symbol(name: &str, size: f32, frame: f32, ink: gpui::Rgba) -> gpui::Div {
    div()
        .flex_none()
        .size(px(frame))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(name).size(size).color(ink))
}

fn title(text: &'static str, theme: &Theme) -> gpui::Div {
    div()
        .flex_1()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_primary))
        .child(text)
}

/// A note under a control (Hint).
fn hint(text: &'static str, theme: &Theme) -> AnyElement {
    div()
        .text_size(px(11.))
        .line_height(px(14.5))
        .text_color(color(&theme.text_secondary))
        .child(text)
        .into_any_element()
}

/// The CSS or JavaScript field (CodeField).
fn code_field(field: AnyElement, theme: &Theme) -> AnyElement {
    div()
        .min_h(px(150.))
        .max_h(px(280.))
        .p(px(8.))
        .rounded(px(8.))
        .bg(color(if theme.dark {
            "rgba(255,255,255,0.06)"
        } else {
            "rgba(0,0,0,0.04)"
        }))
        .font_family(bay_widgets::tokens::mono_font())
        .text_size(px(11.))
        .line_height(px(15.))
        .text_color(color(&theme.text_primary))
        .child(field)
        .into_any_element()
}

/// A round button over the wheel (FieldButton): filled with the text's colour while on.
fn field_button(
    id: &'static str,
    icon: &str,
    tip: &'static str,
    on: bool,
    disabled: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let dark = theme.dark;
    let rest = color(if dark { "#2A2A2CE6" } else { "#FFFFFFE6" });
    let hover = color(if dark { "#3A3A3C" } else { "#FFFFFF" });
    let ink = if on {
        color(if dark { "#000000" } else { "#FFFFFF" })
    } else {
        color(&theme.text_primary)
    };
    div()
        .id(id)
        .tooltip(bay_widgets::tooltip(tip))
        .size(px(28.))
        .rounded(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .when(disabled, |d| d.opacity(0.4))
        .bg(if on { color(&theme.text_primary) } else { rest })
        .when(!on && !disabled, |d| d.hover(move |d| d.bg(hover)))
        .role(gpui::Role::Button)
        .aria_label(tip)
        .child(symbol(icon, 12., 16., ink))
}

/// A font's tile (Tile): Arc's blue while chosen.
fn tile(id: SharedString, tip: &str, on: bool, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let hover = color(&theme.toolbar_pressed);
    div()
        .id(id)
        .tooltip(bay_widgets::tooltip(tip.to_owned()))
        .flex_1()
        .h(px(36.))
        .rounded(px(9.))
        .flex()
        .items_center()
        .justify_center()
        .bg(color(if on { ON } else { &theme.toolbar_hover }))
        .when(!on, |d| d.hover(move |d| d.bg(hover)))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(tip.to_owned()))
}

/// A wide button (BigButton): its icon, title and value, filled with `accent` while on.
fn big_button(
    id: &'static str,
    icon: Option<&str>,
    title: &str,
    value: Option<String>,
    on: bool,
    accent: &str,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let tint = if on {
        gpui::Rgba::from(gpui::white())
    } else {
        color(&theme.text_primary)
    };
    let hover = color(&theme.toolbar_pressed);
    div()
        .id(id)
        .h(px(38.))
        .rounded(px(10.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(color(if on { accent } else { &theme.toolbar_hover }))
        .when(!on, |d| {
            d.hover(move |d| d.bg(hover)).active(move |d| d.bg(hover))
        })
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .children(icon.map(|i| symbol(i, 12., 16., tint)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tint)
                .child(SharedString::from(title.to_owned())),
        )
        .children(value.map(|v| {
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on {
                    color("#FFFFFFCC")
                } else {
                    color(&theme.text_secondary)
                })
                .child(SharedString::from(v))
        }))
}

/// A colour value's slider (Slider): its title and percent over a track the pointer sets.
fn slider(
    key: &'static str,
    label: &'static str,
    value: f64,
    theme: &Theme,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let set = Rc::new(cx.listener(move |e, x: &f32, _, cx| {
        let v = f64::from(*x).clamp(0., 1.);
        e.set_color(cx, |t| match key {
            "contrast" => t.contrast = v,
            "brightness" => t.brightness = v,
            _ => t.saturation = v,
        });
    }));
    let at = value.clamp(0., 1.) as f32;
    let down = set.clone();
    let track = Rc::new(std::cell::Cell::new(gpui::Bounds::<gpui::Pixels>::default()));
    let placed = track.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .flex()
                .text_size(px(11.5))
                .child(
                    div()
                        .flex_1()
                        .text_color(color(&theme.text_secondary))
                        .child(label),
                )
                .child(
                    div()
                        .text_color(color(&theme.text_tertiary))
                        .child(SharedString::from(format!("{}", (value * 100.).round()))),
                ),
        )
        .child(
            div()
                .id(SharedString::from(format!("boost-slider-{key}")))
                .relative()
                .h(px(16.))
                .flex()
                .items_center()
                .role(gpui::Role::Slider)
                .aria_label(label)
                .child(
                    gpui::canvas(move |bounds, _, _| placed.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    let bounds = track.get();
                    let x = f32::from(event.position.x - bounds.origin.x)
                        / f32::from(bounds.size.width).max(1.);
                    down(&x, window, cx);
                })
                .on_drag(SliderDrag(key), |_, _, _, cx| cx.new(|_| DragPreview))
                .on_drag_move::<SliderDrag>(move |event: &DragMoveEvent<SliderDrag>, window, cx| {
                    if event.drag(cx).0 != key {
                        return;
                    }
                    let x = f32::from(event.event.position.x - event.bounds.origin.x)
                        / f32::from(event.bounds.size.width).max(1.);
                    set(&x, window, cx);
                })
                .child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(color(&theme.toolbar_pressed))
                        .child(div().w(relative(at)).h_full().rounded(px(2.)).bg(color(ON))),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(1.))
                        .left(relative(at))
                        .ml(px(-7.))
                        .size(px(14.))
                        .rounded(px(7.))
                        .bg(gpui::white())
                        .border(px(0.5))
                        .border_color(color("#00000040")),
                ),
        )
        .into_any_element()
}
