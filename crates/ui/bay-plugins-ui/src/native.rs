//! Render validated plugin trees. State belongs to the window and the mounted
//! instance, so a replaced or disabled plugin can't inherit another's drafts.
mod markdown;
mod media;

use crate::artwork;
use bay_runtime::plugin_views::{Mount, RenderTimes};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, motion, space};
use bay_widgets::ui::{Field, Ring, Switch, focus_ring, ink, picture_button, style_field, typed};
use bay_widgets::{Icon, ListLayout, color, text_input::TextInput};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Entity, FontWeight, Role, ScrollHandle,
    SharedString, Window, div, prelude::*, px,
};
use serde_json::Value;
use std::{
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// A line of a plugin's text, as `height` counts it.
const LINE: f32 = 18.;
/// How long one pulse takes.
const PULSE: Duration = Duration::from_millis(1400);

pub type Emit = Rc<dyn Fn(String, Value, &mut App)>;
pub type Viewport = Rc<dyn Fn(&Value, &mut App) -> AnyElement>;

/// Local state and render timings share the mounted generation's lifetime.
pub fn render(
    mount: &Mount,
    emit: Emit,
    viewport: Option<Viewport>,
    theme: &Theme,
    cx: &mut App,
) -> AnyElement {
    Native {
        view: Rc::new(View {
            key: mount.key(),
            root: mount.slot == "root",
            emit,
            viewport: viewport.unwrap_or_else(|| Rc::new(|_, _| div().into_any_element())),
            roles: theme.roles(Ground::Window),
            reduced: cx.reduce_motion(),
        }),
        node: mount.view.clone(),
        times: mount.renders.clone(),
    }
    .into_any_element()
}

struct View {
    root: bool,
    key: String,
    emit: Emit,
    viewport: Viewport,
    /// What it's drawn with: every slot is on the window's frame.
    roles: Roles,
    reduced: bool,
}

#[derive(IntoElement)]
struct Native {
    view: Rc<View>,
    node: Arc<Value>,
    times: RenderTimes,
}

impl RenderOnce for Native {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let start = Instant::now();
        let element = div()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .when(self.view.root, |d| d.size_full().overflow_hidden())
            .text_size(px(TextRole::Body.size()))
            .line_height(px(LINE))
            .text_color(ink(self.view.roles.text))
            .child(self.view.node(&self.node, "0", window, cx));
        self.times.record(start.elapsed());
        element
    }
}

fn text<'a>(node: &'a Value, field: &str) -> &'a str {
    node[field].as_str().unwrap_or_default()
}

fn children(node: &Value) -> &[Value] {
    node["children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn has_page(node: &Value) -> bool {
    matches!(text(node, "type"), "web" | "viewport") || children(node).iter().any(has_page)
}

// SDK action IDs rotate on every mount. Using them as GPUI state keys would
// discard drafts and keyboard focus when an unrelated control changes.
fn identity(node: &Value, path: &str) -> String {
    node["key"]
        .as_str()
        .map(|k| format!("key/{k}"))
        .unwrap_or_else(|| path.to_owned())
}

fn valid_input(value: &str) -> bool {
    value.len() <= bay_plugins::view::MAX_INPUT && !value.chars().any(char::is_control)
}

fn number(style: &Value, key: &str) -> Option<f32> {
    style[key].as_u64().map(|n| n as f32)
}

fn line_height(size: f32) -> f32 {
    (size * 1.3).ceil()
}

// Apply validated properties directly to the layout element. An extra wrapper
// would change the flex basis of the browser's live surfaces.
fn styled<D: Styled>(mut element: D, node: &Value) -> D {
    let Some(style) = node.get("style") else {
        return element;
    };
    if let Some(bg) = style["background"].as_str() {
        element = element.bg(color(bg));
    }
    if let Some(fg) = style["foreground"].as_str() {
        element = element.text_color(color(fg));
    }
    if let Some(padding) = number(style, "padding") {
        element = element.p(px(padding));
    }
    if let Some(gap) = number(style, "gap") {
        element = element.gap(px(gap));
    }
    if let Some(radius) = number(style, "radius") {
        element = element.rounded(px(radius));
    }
    if let Some(size) = number(style, "fontSize") {
        element = element
            .text_size(px(size))
            .line_height(px(line_height(size)));
    }
    if let Some(bold) = style["bold"].as_bool() {
        element = element.font_weight(if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        });
    }
    if let Some(width) = number(style, "width") {
        element = element.w(px(width));
    }
    if let Some(height) = number(style, "height") {
        element = element.h(px(height));
    }
    if style["grow"] == true {
        element = element.flex_1().min_w_0().min_h_0();
    }
    element = match text(style, "align") {
        "center" => element.items_center(),
        "start" => element.items_start(),
        _ => element,
    };
    match text(style, "justify") {
        "center" => element.justify_center(),
        "between" => element.justify_between(),
        _ => element,
    }
}

fn height(node: &Value) -> f32 {
    let rows = children(node);
    let style = &node["style"];
    if let Some(height) = number(style, "height") {
        return height;
    }
    let padding = number(style, "padding").unwrap_or(0.);
    let gap = number(style, "gap").unwrap_or(6.);
    let line = number(style, "fontSize").map_or(LINE, line_height);
    let content = match text(node, "type") {
        "input" => 52.,
        "canvas" | "image" => node["height"].as_f64().unwrap_or_default() as f32,
        "column" => {
            rows.iter().map(height).sum::<f32>() + gap * rows.len().saturating_sub(1) as f32
        }
        "row" => rows.iter().map(height).fold(0., f32::max),
        "list" => rows.iter().map(|n| height(n) + 4.).sum::<f32>().min(320.),
        "text" | "markdown" => line * text(node, "text").lines().count().max(1) as f32,
        "button" => return (line + padding * 2.).max(28.),
        "tile" => 56.,
        _ if node["detail"].is_string() => 44.,
        _ => 30.,
    };
    content + 2. * padding
}

impl View {
    fn ink(&self, node: &Value) -> gpui::Rgba {
        let r = &self.roles;
        match text(node, "color") {
            "muted" => ink(r.text_second),
            "accent" => ink(r.link),
            "success" => artwork::success(r.dark),
            "warning" => artwork::warning(r.dark),
            "danger" => ink(r.problem),
            _ => ink(r.text),
        }
    }

    /// A button's box. One with a color of the plugin's own keeps it, and only fades under the pointer.
    fn button(&self, node: &Value, id: SharedString) -> gpui::Stateful<gpui::Div> {
        let r = &self.roles;
        let frame = typed(div().id(id), TextRole::Label)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px(px(space::ROW))
            .rounded(px(corner::CONTROL));
        let frame = if node["style"]["background"].is_string() {
            frame.hover(|h| h.opacity(0.85)).active(|h| h.opacity(0.7))
        } else {
            let (rest, hover, pressed, words) = if node["active"] == true {
                (r.action, r.action_hover, r.action_pressed, r.on_action)
            } else {
                (r.control, r.control_hover, r.control_pressed, r.text)
            };
            frame
                .bg(ink(rest))
                .text_color(ink(words))
                .hover(move |d| d.bg(ink(hover)))
                .active(move |d| d.bg(ink(pressed)))
        };
        frame.child(text(node, "label").to_owned())
    }

    fn node(
        self: &Rc<Self>,
        node: &Value,
        path: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let kind = text(node, "type");
        let id = SharedString::from(format!(
            "plugin/{}/{kind}/{}",
            self.key,
            identity(node, path)
        ));
        let label = text(node, "label");
        let action = text(node, "action").to_owned();
        let emit = self.emit.clone();
        let content = match kind {
            "row" | "column" => styled(
                div()
                    .flex()
                    .min_w_0()
                    .min_h_0()
                    .gap(px(6.))
                    .when(has_page(node) || (self.root && path == "0"), |d| d.flex_1())
                    .when(kind == "column", |d| d.flex_col()),
                node,
            )
            .children(
                children(node)
                    .iter()
                    .enumerate()
                    .map(|(i, n)| self.node(n, &format!("{path}/{i}"), window, cx)),
            )
            .into_any_element(),
            "list" => self.list(node, path, id.clone(), window, cx),
            "text" => styled(
                div().when(node["color"].is_string(), |d| d.text_color(self.ink(node))),
                node,
            )
            .child(text(node, "text").to_owned())
            .into_any_element(),
            "markdown" => styled(
                div().when(node["color"].is_string(), |d| d.text_color(self.ink(node))),
                node,
            )
            .child(markdown::styled(text(node, "text"), &self.roles))
            .into_any_element(),
            "button" => {
                let frame = styled(self.button(node, id.clone()).h(px(height(node))), node)
                    .max_w_full()
                    .overflow_hidden()
                    .when_some(node["detail"].as_str(), |d, s| {
                        d.aria_description(SharedString::from(s.to_owned()))
                            .tooltip(bay_widgets::tooltip(s.to_owned()))
                    });
                let radius = number(&node["style"], "radius").unwrap_or(corner::CONTROL);
                picture_button(
                    frame,
                    label.to_owned(),
                    radius,
                    &self.roles,
                    move |_, _, cx| emit(action.clone(), Value::Null, cx),
                )
                .into_any_element()
            }
            "input" => self.input(node, id.clone(), window, cx),
            "toggle" => {
                let checked = node["checked"] == true;
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .justify_between()
                    .child(div().truncate().child(label.to_owned()))
                    .child(
                        Switch::new(id.clone(), label.to_owned(), checked, &self.roles).on_click(
                            move |_, _, cx| emit(action.clone(), Value::Bool(!checked), cx),
                        ),
                    )
                    .into_any_element()
            }
            "tab" | "tile" | "folder" | "group" | "hover" => self.browser_item(node, id.clone()),
            "image" => media::picture(node, id.clone(), window, cx),
            "canvas" => media::drawing(self, node),
            "web" | "viewport" => (self.viewport)(node, cx),
            _ => div().into_any_element(),
        };
        if self.reduced || node["animate"].is_null() {
            return content;
        }
        let id = SharedString::from(format!("{id}/animation"));
        let wrapper = div().when(has_page(node), |d| d.flex().flex_1().min_w_0().min_h_0());
        match text(node, "animate") {
            "fade" => wrapper
                .child(content)
                .with_animation(
                    id,
                    Animation::new(Duration::from_secs_f64(motion::SWITCH)),
                    |d, t| d.opacity(t),
                )
                .into_any_element(),
            "pulse" => wrapper
                .child(content)
                .with_animation(
                    id,
                    Animation::new(PULSE).repeat().with_max_fps(30.),
                    |d, t| d.opacity(0.75 + 0.25 * (t * std::f32::consts::TAU).cos()),
                )
                .into_any_element(),
            _ => content,
        }
    }

    fn list(
        self: &Rc<Self>,
        node: &Value,
        path: &str,
        id: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let scroll =
            window.use_keyed_state(SharedString::from(format!("{id}/scroll")), cx, |_, _| {
                ScrollHandle::new()
            });
        let handle = scroll.read(cx).clone();
        let rows = children(node).to_vec();
        let layout = ListLayout::from_heights(rows.iter().map(|n| height(n).max(LINE) + 4.));
        let view = self.clone();
        let path = path.to_owned();
        div()
            .w_full()
            .h(px(layout.total_height().min(320.)))
            .id(SharedString::from(format!("{id}/navigation")))
            .role(Role::List)
            .focusable()
            .tab_stop(true)
            .on_focus_visible_paint(focus_ring(Ring::Within(corner::SMALL), &self.roles))
            .on_key_down(move |event, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let extent = handle.bounds().size.height;
                let edge = -handle.max_offset().y;
                let mut offset = handle.offset();
                let y = match event.keystroke.key.as_str() {
                    "pageup" => offset.y + extent,
                    "pagedown" => offset.y - extent,
                    _ => return,
                };
                offset.y = y.max(edge).min(px(0.));
                handle.set_offset(offset);
                window.refresh();
                cx.stop_propagation();
            })
            .min_h_0()
            .child(bay_widgets::virtual_list_laid_out(
                id,
                layout,
                scroll.read(cx),
                move |range, window, cx| {
                    range
                        .map(|i| {
                            div()
                                .id(("plugin-row", i))
                                .role(Role::ListItem)
                                .aria_position_in_set(i + 1)
                                .aria_size_of_set(rows.len())
                                .size_full()
                                .overflow_hidden()
                                .child(view.node(&rows[i], &format!("{path}/{i}"), window, cx))
                                .into_any_element()
                        })
                        .collect()
                },
            ))
            .into_any_element()
    }

    fn browser_item(&self, node: &Value, id: SharedString) -> AnyElement {
        let kind = text(node, "type");
        let label = text(node, "label");
        let active = node["active"] == true;
        let tile = kind == "tile";
        let icon = match kind {
            "folder" => "folder",
            "group" => "square.stack",
            _ => "globe",
        };
        let r = &self.roles;
        let radius = number(&node["style"], "radius").unwrap_or(corner::CONTROL);
        let custom = node["style"]["foreground"].as_str().map(color);
        let fg = if let Some(fg) = custom {
            fg
        } else if active {
            ink(self.roles.text)
        } else {
            self.ink(node)
        };
        let mut row = div()
            .id(id)
            .flex()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .gap(px(space::LABEL))
            .px(px(space::SMALL))
            .h(px(height(node)))
            .rounded(px(radius))
            .text_color(fg)
            .aria_label(SharedString::from(label.to_owned()))
            .when(tile, |d| {
                d.flex_col()
                    .gap(px(3.))
                    .justify_center()
                    .bg(ink(r.control))
                    .border_1()
                    .border_color(ink(r.control_edge))
            })
            .when(kind == "hover", |d| {
                d.bg(ink(r.group))
                    .border_1()
                    .border_color(ink(r.group_edge))
            })
            .when(active, |d| {
                d.bg(ink(r.selected))
                    .when(tile, |d| d.border_color(ink(r.accent)))
            })
            .child(Icon::new(icon).size(if tile { 18. } else { 14. }).color(fg))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when(kind == "group", |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(div().truncate().child(label.to_owned()))
                    .when_some(node["detail"].as_str().filter(|_| !tile), |d, s| {
                        d.child(
                            typed(div(), TextRole::Support)
                                .truncate()
                                .text_color(custom.unwrap_or(ink(self.roles.text_second)))
                                .child(s.to_owned()),
                        )
                    }),
            )
            .when_some(node["detail"].as_str(), |d, s| {
                d.aria_description(SharedString::from(s.to_owned()))
                    .tooltip(bay_widgets::tooltip(s.to_owned()))
            });
        if let Some(action) = node["action"].as_str() {
            let action = action.to_owned();
            let emit = self.emit.clone();
            let hover = ink(r.hovered);
            let pressed = ink(r.selected);
            row = row
                .role(Role::Button)
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(focus_ring(Ring::Within(radius), &self.roles))
                .when(matches!(kind, "tab" | "tile"), |d| {
                    d.role(Role::Tab).aria_selected(active)
                })
                .cursor_pointer()
                .hover(move |s| {
                    if custom.is_some() {
                        s.opacity(0.85)
                    } else {
                        s.bg(hover)
                    }
                })
                .active(move |s| {
                    if custom.is_some() {
                        s.opacity(0.7)
                    } else {
                        s.bg(pressed)
                    }
                })
                .on_click(move |_, _, cx| emit(action.clone(), Value::Null, cx));
        }
        styled(row, node).into_any_element()
    }

    fn input(
        &self,
        node: &Value,
        id: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        struct Draft {
            field: Entity<TextInput>,
            last_value: Option<String>,
            /// The colors it's drawn in.
            styled: Option<Roles>,
            invalid: bool,
            _edit: gpui::Subscription,
        }
        let label = text(node, "label");
        let placeholder = text(node, "placeholder");
        let clear = node["clearOnSubmit"] == true;
        let value = text(node, "value");
        let action = text(node, "action").to_owned();
        let draft = window.use_keyed_state(id, cx, |_, cx| {
            let field = cx.new(|cx| TextInput::new(placeholder.to_owned(), cx));
            let edit = cx.subscribe(
                &field,
                |draft: &mut Draft, field, _: &bay_widgets::text_input::TextChanged, cx| {
                    let invalid = !valid_input(field.read(cx).text());
                    if invalid != draft.invalid {
                        draft.invalid = invalid;
                        cx.notify();
                    }
                },
            );
            Draft {
                field,
                last_value: None,
                styled: None,
                invalid: false,
                _edit: edit,
            }
        });
        let field = draft.update(cx, |draft, cx| {
            if draft.styled != Some(self.roles) {
                draft.styled = Some(self.roles);
                style_field(&draft.field, &self.roles, cx);
            }
            draft.field.update(cx, |input, cx| {
                input.set_placeholder(placeholder.to_owned(), cx);
                input.set_accessibility_label(label.to_owned(), cx);
                if draft.last_value.as_deref() != Some(value) && !input.is_composing() {
                    input.set_text(value.to_owned(), cx);
                    input.move_to_end(cx);
                    draft.last_value = Some(value.to_owned());
                    draft.invalid = false;
                }
            });
            draft.field.clone()
        });
        let emit = self.emit.clone();
        let invalid = draft.read(cx).invalid;
        let r = &self.roles;
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(space::TIGHT))
            .child(
                typed(div(), TextRole::Support)
                    .text_color(ink(if invalid { r.problem } else { r.text_second }))
                    .truncate()
                    .child(if invalid {
                        format!(
                            "{label} · Use one line, up to {} bytes",
                            bay_plugins::view::MAX_INPUT
                        )
                    } else {
                        label.to_owned()
                    }),
            )
            .child(Field::new(&field, r))
            .on_key_down(move |event, _, cx| {
                let input = field.read(cx);
                if event.keystroke.key == "enter"
                    && !event.keystroke.modifiers.modified()
                    && !input.is_composing()
                {
                    let value = valid_input(input.text()).then(|| input.text().to_owned());
                    cx.stop_propagation();
                    if let Some(value) = value {
                        if clear {
                            field.update(cx, |input, cx| input.set_text("", cx));
                        }
                        emit(action.clone(), Value::String(value), cx);
                    }
                }
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn draft_identity_survives_new_callback_ids_and_keyed_reordering() {
        let mut input = json!({"type":"input","key":"new-task","action":"v1"});
        let key = identity(&input, "0/1");
        input["action"] = json!("v3");
        assert_eq!(key, identity(&input, "0/2"));
        input["key"] = json!("other-task");
        assert_ne!(key, identity(&input, "0/1"));
    }

    #[test]
    fn submissions_match_protocol_for_multibyte_text_and_control_characters() {
        let input = json!({"type":"input","label":"Draft","action":"submit"});
        for s in [
            "🦀".repeat(1024),
            "🦀".repeat(1025),
            "a\nb".to_owned(),
            String::new(),
        ] {
            assert_eq!(
                valid_input(&s),
                bay_plugins::view::validate_event(&input, "submit", &json!(s))
            );
        }
    }

    #[test]
    fn list_rows_account_for_styled_gaps_padding_and_text() {
        let row = json!({"type":"column","style":{"gap":4,"padding":8},"children":[
            {"type":"text","style":{"fontSize":20},"text":"Title"},
            {"type":"text","style":{"height":30},"text":"Subtitle"}
        ]});
        assert_eq!(height(&row), 16. + 4. + 26. + 30.);
    }

    #[test]
    fn layout_finds_nested_surfaces_but_does_not_expand_normal_panels() {
        let list = json!({"type":"list","children":vec![json!({"type":"text","text":"row"});512]});
        assert_eq!(height(&list), 320.);
        assert!(!has_page(&list));
        let column = json!({"type":"column","children":[list,{"type":"row","children":[{"type":"viewport","tabId":"one"}]}]});
        assert!(has_page(&column));
    }
}
