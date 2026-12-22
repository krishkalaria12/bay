//! The settings' form pieces (components/settings/controls.tsx): section headers, grouped rows with separators, the
//! switch, and rows that change one of the store's settings.

use bay_theme::Theme;
use bay_theme::form::{FIELD_PADDING, SEARCH_HEIGHT, SEARCH_RADIUS, form_colors};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, App, Div, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::Value;

use crate::Host;
use crate::focus_ring::{Focus, toggled};

thread_local! {
    /// The setting the sidebar's search chose, by title, and where its row was last drawn (useSearchHighlight).
    static MARK: std::cell::RefCell<Option<(String, Option<gpui::Bounds<gpui::Pixels>>)>> =
        const { std::cell::RefCell::new(None) };
    static BOUNDS: std::cell::RefCell<std::collections::BTreeMap<String, gpui::Bounds<gpui::Pixels>>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    static FIELDS: std::cell::RefCell<Vec<gpui::WeakEntity<bay_widgets::text_input::TextInput>>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn remember_field(field: &Entity<bay_widgets::text_input::TextInput>) {
    FIELDS.with_borrow_mut(|fields| fields.push(field.downgrade()));
}

pub fn style_fields(theme: &Theme, cx: &mut App) {
    FIELDS.with_borrow_mut(|fields| {
        fields.retain(|field| {
            let Some(field) = field.upgrade() else {
                return false;
            };
            field.update(cx, |field, cx| {
                field.set_selection_color(color(&theme.selection).into(), cx);
                let cursor = if field.is_multiline() {
                    form_colors(theme.dark).accent
                } else {
                    &theme.text_primary
                };
                field.set_cursor_color(color(cursor).into(), cx);
                field.set_placeholder_color(color(&theme.text_tertiary).into(), cx);
                field.set_tab_navigation(true, cx);
            });
            true
        })
    });
}

/// Layout measurements for the background harness, with no input or field contents.
pub fn geometry() -> serde_json::Value {
    BOUNDS.with_borrow(|bounds| serde_json::Value::Object(bounds.iter().map(|(id, b)| {
        (id.clone(), serde_json::json!({"x": f32::from(b.left()), "y": f32::from(b.top()), "width": f32::from(b.size.width), "height": f32::from(b.size.height)}))
    }).collect()))
}

/// Translate the same probes used by search into the pane's unscrolled coordinates.
pub fn row_tops(scroll: &gpui::ScrollHandle) -> Vec<(String, f32)> {
    let origin = scroll.bounds().top() + scroll.offset().y;
    let mut rows = BOUNDS.with_borrow(|bounds| {
        bounds
            .iter()
            .filter(|(id, _)| id.starts_with("row-") || id.starts_with("section-"))
            .map(|(id, bounds)| (id.clone(), f32::from(bounds.top() - origin)))
            .collect::<Vec<_>>()
    });
    rows.sort_by(|a, b| a.1.total_cmp(&b.1));
    rows
}

pub fn probe(id: impl Into<String>) -> AnyElement {
    let id = id.into();
    gpui::canvas(
        move |bounds, _, _| {
            BOUNDS.with_borrow_mut(|all| {
                all.insert(id.clone(), bounds);
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Marks the setting with this title for a moment (None: none).
pub fn set_mark(title: Option<String>) {
    MARK.with_borrow_mut(|m| *m = title.map(|t| (t, None)));
}

/// Where the marked setting's row was drawn, once it has been.
pub fn mark_bounds() -> Option<gpui::Bounds<gpui::Pixels>> {
    MARK.with_borrow(|m| m.as_ref().and_then(|(_, b)| *b))
}

fn marked(title: &str) -> bool {
    MARK.with_borrow(|m| m.as_ref().is_some_and(|(t, _)| t == title))
}

/// Records where the marked row is drawn, so the pane can scroll to it.
fn mark_probe() -> AnyElement {
    gpui::canvas(
        |bounds, _, _| {
            MARK.with_borrow_mut(|m| {
                if let Some((_, b)) = m.as_mut() {
                    *b = Some(bounds);
                }
            })
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Text `size` points tall in `ink`.
pub fn text_in(size: f32, ink: &str) -> Div {
    div().text_size(px(size)).text_color(color(ink))
}

/// A box that centres what it holds.
pub fn centered() -> Div {
    div().flex().items_center().justify_center()
}

/// A section's title over its group, with what it's for under it (SectionHeader).
pub fn section_header(theme: &Theme, title: &str, description: Option<&str>) -> AnyElement {
    let text = description.map(|text| SharedString::from(text.to_owned()).into_any_element());
    section_header_with(theme, title, text)
}

/// A section's title over a description that's more than plain text.
pub fn section_header_with(
    theme: &Theme,
    title: &str,
    description: Option<AnyElement>,
) -> AnyElement {
    section_header_action(theme, title, description, None)
}

/// A section header's text and optional trailing action share the same horizontal inset.
pub fn section_header_action(
    theme: &Theme,
    title: &str,
    description: Option<AnyElement>,
    action: Option<AnyElement>,
) -> AnyElement {
    let mark = marked(title);
    div()
        .relative()
        .child(probe(format!("section-{title}")))
        .when(mark, |d| d.child(mark_probe()))
        .mt(px(22.))
        .mb(px(8.))
        .px(px(2.))
        .flex()
        .items_end()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if mark {
                            color(form_colors(theme.dark).accent)
                        } else {
                            color(&theme.text_primary)
                        })
                        .child(SharedString::from(title.to_owned())),
                )
                .when_some(description, |d, text| {
                    d.child(
                        text_in(12., &theme.text_secondary)
                            .mt(px(3.))
                            .line_height(px(16.))
                            .child(text),
                    )
                }),
        )
        .children(action)
        .into_any_element()
}

/// Rows in a rounded box, a hairline between each (Group).
pub fn group(theme: &Theme, rows: Vec<AnyElement>) -> AnyElement {
    let form = form_colors(theme.dark);
    let count = rows.len();
    div()
        .rounded(px(12.))
        .bg(color(form.group))
        .border(px(1.))
        .border_color(color(form.group_border))
        .overflow_hidden()
        .children(rows.into_iter().enumerate().flat_map(move |(i, row)| {
            let line = (i > 0 && i < count).then(|| {
                div()
                    .h(px(1.))
                    .mx(px(12.))
                    .bg(color(form.separator))
                    .into_any_element()
            });
            line.into_iter().chain([row])
        }))
        .into_any_element()
}

/// A row: its title and what it does on the left, its control on the right (Row).
pub fn row(
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    control: Option<AnyElement>,
) -> AnyElement {
    row_body(theme, title, description, control).into_any_element()
}

/// Expose a status even when there is no interactive control to carry its label.
pub fn status_row(
    theme: &Theme,
    title: &'static str,
    status: &str,
    control: Option<AnyElement>,
) -> AnyElement {
    row_body(theme, title, Some(status), control)
        .id(title)
        .role(gpui::Role::Group)
        .aria_label(title)
        .aria_description(SharedString::from(status.to_owned()))
        .into_any_element()
}

fn row_body(
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    control: Option<AnyElement>,
) -> Div {
    let mark = marked(title);
    div()
        .relative()
        .child(probe(format!("row-{title}")))
        .when(mark, |d| {
            d.bg(color(&format!("{}2E", form_colors(theme.dark).accent)))
                .child(mark_probe())
        })
        .min_h(px(40.))
        .px(px(12.))
        .py(px(9.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    text_in(13., &theme.text_primary).child(SharedString::from(title.to_owned())),
                )
                .when_some(description, |d, text| {
                    d.child(
                        text_in(11.5, &theme.text_secondary)
                            .mt(px(2.))
                            .line_height(px(15.))
                            .child(SharedString::from(text.to_owned())),
                    )
                }),
        )
        .children(control)
}

/// A row with an icon before its title (Row's `icon`).
pub fn icon_row(
    theme: &Theme,
    icon: AnyElement,
    title: &str,
    description: Option<&str>,
    control: Option<AnyElement>,
) -> AnyElement {
    let lead = centered()
        .flex_none()
        .min_w(px(16.))
        .min_h(px(16.))
        .child(icon);
    row_after(lead, row(theme, title, description, control))
}

/// A row after something at its start, inset as the row's own content.
pub fn row_after(lead: Div, row: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .pl(px(12.))
        .child(lead)
        .child(div().flex_1().min_w_0().child(row))
        .into_any_element()
}

thread_local! {
    static FLIPS: std::cell::RefCell<std::collections::HashMap<String, bay_runtime::settings_panes::toggle::Toggle>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static PANE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static REDUCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A pane remount starts each switch at its current value, as useSharedValue does.
pub fn prepare(pane: String, reduced: bool) {
    BOUNDS.with_borrow_mut(|bounds| bounds.clear());
    PANE.with_borrow_mut(|previous| {
        if *previous != pane {
            FLIPS.with_borrow_mut(|switches| switches.clear());
            *previous = pane;
        }
    });
    REDUCED.set(reduced);
}

fn mix(from: gpui::Rgba, to: gpui::Rgba, t: f32) -> gpui::Rgba {
    use bay_runtime::settings_panes::toggle::color_channel;
    gpui::Rgba {
        r: color_channel(from.r, to.r, t),
        g: color_channel(from.g, to.g, t),
        b: color_channel(from.b, to.b, t),
        a: from.a + (to.a - from.a) * t,
    }
}

/// The switch (Toggle): its track fades to the accent and its knob slides over as it flips.
pub fn toggle(
    id: impl Into<gpui::ElementId>,
    on: bool,
    disabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    use bay_runtime::settings_panes::toggle::Toggle;
    use gpui::{Animation, AnimationExt};
    let form = form_colors(theme.dark);
    let id: gpui::ElementId = id.into();
    let key = id.to_string();
    let now = bay_widgets::clock::now();
    let motion = FLIPS.with_borrow_mut(|m| {
        let seen = m.entry(key.clone()).or_insert_with(|| Toggle::new(on));
        seen.update(on, REDUCED.get(), now);
        *seen
    });
    let (off, accent) = (color(form.switch_off), color(form.accent));
    let trace_key = key.clone();
    let reduced = REDUCED.get();
    let track = move |d: Div, t: f32| {
        super::motion_probe::record(&trace_key, t, motion.generation, reduced);
        d.size_full()
            .p(px(1.5))
            .rounded(px(9.))
            .bg(mix(off, accent, t))
            .child(
                div()
                    .ml(px(14. * t))
                    .size(px(15.))
                    .rounded(px(7.5))
                    .bg(gpui::white())
                    .border(px(0.5))
                    .border_color(color("rgba(0,0,0,0.12)")),
            )
    };
    let body = if !motion.moving(now) {
        track(div(), motion.to as f32).into_any_element()
    } else {
        div()
            .size_full()
            .with_animation(
                SharedString::from(format!("{key}-flip-{}", motion.generation)),
                Animation::new(std::time::Duration::from_secs_f64(Toggle::SECONDS)),
                move |d, t| {
                    track(
                        d,
                        motion.value(motion.start + f64::from(t) * Toggle::SECONDS) as f32,
                    )
                },
            )
            .into_any_element()
    };
    div()
        .id(id)
        .relative()
        .child(probe(format!("toggle-{key}")))
        .flex_none()
        .w(px(32.))
        .h(px(18.))
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| d.focus_ring(theme.dark))
        .role(gpui::Role::Switch)
        .aria_disabled(disabled)
        .aria_toggled(toggled(on))
        .child(body)
}

/// A row whose switch, labelled with the row's title, hears clicks while it's on.
pub fn switch_row(
    theme: &Theme,
    id: impl Into<gpui::ElementId>,
    title: &str,
    description: Option<&str>,
    on: bool,
    enabled: bool,
    click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    let switch = toggle(id, on, !enabled, theme)
        .aria_label(SharedString::from(title.to_owned()))
        .when(enabled, |d| d.on_click(click))
        .into_any_element();
    row(theme, title, description, Some(switch))
}

/// A setting's value as a switch reads it.
pub fn setting_on(host: &Host, key: &str, cx: &App) -> bool {
    host.store(cx).settings.flag(key) == Some(true)
}

/// Writes a setting (updateSettings).
pub fn set_setting(host: &Host, key: &str, value: Value, cx: &mut App) {
    let key = key.to_owned();
    host.edit(cx, |b| b.update_settings([(key, value)]));
}

/// A row whose switch turns a setting on and off (SettingToggle).
pub fn setting_toggle(
    host: &Host,
    theme: &Theme,
    key: &'static str,
    title: &str,
    description: Option<&str>,
    cx: &App,
) -> AnyElement {
    let on = setting_on(host, key, cx);
    let host = host.clone();
    let switch = toggle(
        SharedString::from(format!("setting-{key}")),
        on,
        false,
        theme,
    )
    .aria_label(SharedString::from(title.to_owned()))
    .when_some(description, |d, hint| {
        d.aria_description(SharedString::from(hint.to_owned()))
    })
    .on_click(move |_, _, cx| set_setting(&host, key, Value::Bool(!on), cx))
    .into_any_element();
    row(theme, title, description, Some(switch))
}

/// A row with a pop-up of choices for a setting (PopUp): `options` are (value, title).
pub fn setting_pop_up(
    host: &Host,
    theme: &Theme,
    key: &'static str,
    title: &str,
    description: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    cx: &App,
) -> AnyElement {
    let current = host
        .store(cx)
        .settings
        .str(key)
        .unwrap_or_default()
        .to_owned();
    pop_up_row(theme, title, description, options, &current, 190., {
        let host = host.clone();
        move |value, cx| set_setting(&host, key, Value::String(value.to_owned()), cx)
    })
}

/// A row with a pop-up of `options`, `current` chosen; `chosen` hears a different one.
pub fn pop_up_row(
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    current: &str,
    min_width: f32,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> AnyElement {
    let shown = options
        .iter()
        .find(|(v, _)| *v == current)
        .map_or("", |(_, t)| *t);
    let options = options
        .iter()
        .map(|(v, t)| Choice::Option((*v).to_owned(), (*t).to_owned()))
        .collect();
    let control = pop_up_control(
        format!("popup-{title}"),
        options,
        current,
        min_width,
        false,
        theme,
        chosen,
    )
    .aria_label(SharedString::from(title.to_owned()))
    .aria_value(shown)
    .when_some(description, |d, hint| {
        d.aria_description(SharedString::from(hint.to_owned()))
    })
    .into_any_element();
    row(theme, title, description, Some(control))
}

/// An option of a pop-up made at run time: (value, title), or a line between options.
pub enum Choice {
    Option(String, String),
    Separator,
}

impl From<(String, String)> for Choice {
    fn from((value, title): (String, String)) -> Self {
        Self::Option(value, title)
    }
}

/// A pop-up (PopUp) of `options`, `current` chosen; `chosen` hears a different one. Dimmed and deaf when off.
pub fn pop_up_control(
    id: impl Into<SharedString>,
    options: Vec<Choice>,
    current: &str,
    min_width: f32,
    disabled: bool,
    theme: &Theme,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> Stateful<Div> {
    let chosen = std::rc::Rc::new(chosen);
    let shown = options
        .iter()
        .find_map(|c| match c {
            Choice::Option(v, t) if v == current => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let current = current.to_owned();
    pop_up(id.into(), &shown, min_width, !disabled, theme).when(!disabled, |d| {
        d.on_click(move |_, window, cx| {
            let items: Vec<MenuItem> = options
                .iter()
                .map(|c| match c {
                    Choice::Option(v, t) => {
                        MenuItem::action(v.clone(), t.clone()).checked(*v == current)
                    }
                    Choice::Separator => MenuItem::separator(),
                })
                .collect();
            let (chosen, current) = (chosen.clone(), current.clone());
            bay_platform::menus::show(window, items, cx, move |answer, cx| {
                if let Ok(Some(choice)) = answer
                    && choice != current
                {
                    chosen(&choice, cx);
                }
            });
        })
    })
}

/// The pop-up's button; the native form's intrinsic minimum resolves to this width, kept local to Settings.
pub fn pop_up(
    id: impl Into<gpui::ElementId>,
    title: &str,
    width: f32,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let id = id.into();
    let probe = probe(format!("popup-{id}"));
    bay_widgets::controls::pop_up(id, title, width, theme)
        .relative()
        .child(probe)
        .flex_none()
        .w(px(width))
        .when(enabled, |d| d.focus_ring(theme.dark))
        .aria_disabled(!enabled)
        .when(!enabled, |d| {
            d.tab_stop(false).active(|style| style).opacity(0.45)
        })
}

/// The earlier panes' push button, with the same keyboard access as Button.
pub fn push_button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    primary: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let id = id.into();
    let bounds = probe(format!("button-{id}"));
    bay_widgets::controls::button(id, title, primary, theme)
        .relative()
        .child(bounds)
        .focus_ring(theme.dark)
}

pub fn checkbox(id: impl Into<gpui::ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    bay_widgets::controls::checkbox(id, on, theme).focus_ring(theme.dark)
}

/// A button's look (Button's `kind`): `Link` is React's "plain", accent text with no box.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Default,
    Primary,
    Destructive,
    Link,
}

/// A push button (Button), a symbol before its title when given; one that's off is dimmed, and its caller leaves it
/// without a click.
pub fn button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    kind: ButtonKind,
    icon: Option<&str>,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    let ink = match kind {
        ButtonKind::Primary => gpui::white().into(),
        ButtonKind::Destructive => color(form.destructive),
        ButtonKind::Link => color(form.accent),
        ButtonKind::Default => color(&theme.text_primary),
    };
    let id = id.into();
    let probe = probe(format!("button-{id}"));
    let base = div()
        .id(id)
        .relative()
        .child(probe)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .text_size(px(13.))
        .text_color(ink)
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .aria_disabled(!enabled)
        .when(!enabled, |d| d.opacity(0.45))
        .when(enabled, |d| d.focus_ring(theme.dark))
        .when_some(icon, |d, icon| {
            d.child(
                centered()
                    .size(px(13.))
                    .child(Icon::new(icon).size(11.).color(ink)),
            )
        });
    let title = SharedString::from(title.to_owned());
    match kind {
        ButtonKind::Link => base.child(div().hover(|d| d.underline()).child(title)),
        ButtonKind::Primary => base
            .h(px(22.))
            .px(px(10.))
            .rounded(px(5.5))
            .bg(color(form.accent))
            .when(enabled, |d| d.active(|d| d.bg(color("#0060D0"))))
            .child(title),
        ButtonKind::Default | ButtonKind::Destructive => base
            .h(px(22.))
            .px(px(10.))
            .rounded(px(5.5))
            .bg(color(form.control))
            .border(px(1.))
            .border_color(color(form.control_border))
            .hover(|d| d.bg(color(form.control_hover)))
            .when(enabled, |d| d.active(|d| d.bg(color(form.control_pressed))))
            .child(title),
    }
}

/// A text field's box, `width` wide or the row's.
pub fn field_box(
    theme: &Theme,
    field: &Entity<bay_widgets::text_input::TextInput>,
    width: Option<f32>,
) -> AnyElement {
    bay_widgets::controls::field_box(theme, field, width)
        .child(probe(format!("field-{:?}", field.entity_id())))
        .into_any_element()
}

/// SearchField in Settings, including its clear button and Escape behavior.
pub fn search_field(
    theme: &Theme,
    field: &Entity<bay_widgets::text_input::TextInput>,
    cx: &mut App,
) -> AnyElement {
    let form = form_colors(theme.dark);
    field.update(cx, |field, cx| {
        field.style(color(&theme.text_tertiary).into(), 13., cx)
    });
    let clear = field.clone();
    let escape = field.clone();
    let nonempty = !field.read(cx).text().is_empty();
    let id = format!("settings-search-{:?}", field.entity_id());
    div()
        .id(SharedString::from(id.clone()))
        .relative()
        .h(px(SEARCH_HEIGHT))
        .px(px(FIELD_PADDING))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(SEARCH_RADIUS))
        .bg(color(form.field))
        .border(px(1.))
        .border_color(color(form.field_border))
        .child(probe(id))
        .on_key_down(move |event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                escape.update(cx, |field, cx| field.set_text("", cx));
                cx.stop_propagation();
            }
        })
        .child(
            centered().size(px(14.)).flex_none().child(
                Icon::new("magnifyingglass")
                    .size(12.)
                    .color(color(&theme.text_secondary)),
            ),
        )
        .child(div().flex_1().min_w_0().child(field.clone()))
        .when(nonempty, |d| {
            d.child(
                div()
                    .id(SharedString::from(format!(
                        "settings-search-clear-{:?}",
                        field.entity_id()
                    )))
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(bay_widgets::tooltip("Clear"))
                    .focus_ring(theme.dark)
                    .on_click(move |_, _, cx| clear.update(cx, |field, cx| field.set_text("", cx)))
                    .child(
                        Icon::new("xmark.circle.fill")
                            .size(12.)
                            .color(color(&theme.text_tertiary)),
                    ),
            )
        })
        .into_any_element()
}

/// The shadow under a sheet's panel (Sheet's Surface: radius 30, 12 down, the theme's panel shadow).
pub fn sheet_shadow(theme: &Theme) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
        offset: gpui::point(px(0.), px(12.)),
        blur_radius: px(30.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// A pane not drawn yet: what it holds, and that it comes later.
pub fn not_yet(theme: &Theme, icon: &str, title: &str) -> AnyElement {
    div()
        .mt(px(80.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .child(Icon::new(icon).size(30.).color(color(&theme.text_tertiary)))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            text_in(13., &theme.text_tertiary)
                .child("This pane comes with a later part of the GPUI app."),
        )
        .into_any_element()
}
