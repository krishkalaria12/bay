//! New Space and a space's name and look, at the sidebar's foot (spaces/NewSpace.tsx, ThemeEditor.tsx ThemeControls):
//! start empty or with the shown tab, name it and choose its emoji, choose its look on the colour wheel (the window shows
//! it meanwhile), then whether it shares the current space's sign-ins. Editing a space goes straight to its name and
//! look, and Done keeps them.

use bay_state::JsNumber;
use bay_state::model::SpaceTheme;
use bay_state::store::{SPACE_EMOJI, SpacePatch};
use bay_theme::Theme;
use bay_theme::look::{
    DEFAULT_GRAIN, DEFAULT_INTENSITY, Harmony, MAX_THEME_COLORS, SPACE_COLORS, THEME_PRESETS,
    default_harmony, harmonize, harmony_after_removing, next_harmony, wheel_color, wheel_position,
};
use bay_widgets::text_input::TextInput;
use bay_widgets::{GlassPanel, Icon, color};
use gpui::{
    AnimationExt, AnyElement, App, Context, Div, DragMoveEvent, Entity, FocusHandle, Focusable,
    KeyBinding, Role, SharedString, Stateful, Window, actions, deferred, div, prelude::*, px,
};

use crate::app::{Shell, update_store};

actions!(space_panel, [Close, Submit]);

const PAD: f32 = 14.;
const FIELD_HEIGHT: f32 = 168.;
const WHEEL_STEPS: usize = 64;
const SWATCH: f32 = 18.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some("SpacePanel")),
        KeyBinding::new("enter", Submit, Some("SpacePanel")),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Start,
    Name,
    Look,
    SignIns,
}

/// A look being chosen: a preset colour, or a theme of its own; and whether it follows the page's colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub color: String,
    pub theme: Option<SpaceTheme>,
    pub follow_site: Option<bool>,
}

pub struct SpacePanel {
    shell: Entity<Shell>,
    window_id: String,
    /// The space edited, or None for a new one.
    space: Option<String>,
    step: Step,
    take: bool,
    name: Entity<TextInput>,
    icon: String,
    picking_icon: bool,
    pub look: Look,
    harmony: Harmony,
    shared: bool,
    page: usize,
    focus: FocusHandle,
}

fn space_theme(colors: Vec<String>, intensity: f64, grain: f64) -> SpaceTheme {
    SpaceTheme {
        colors,
        intensity: JsNumber(intensity),
        grain: JsNumber(grain),
        extra: Default::default(),
    }
}

impl SpacePanel {
    /// For `space` (its name and look), or a new space (`None`), `at_look` opening on its look.
    pub fn new(
        shell: Entity<Shell>,
        window_id: String,
        space: Option<String>,
        at_look: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new("Name", cx));
        let (icon, look, text) = {
            let b = &shell.read(cx).store;
            match space.as_ref().and_then(|id| b.spaces.get(id)) {
                Some(s) => {
                    let text = s.name.clone();
                    (
                        s.icon.clone().unwrap_or_else(|| "✨".to_owned()),
                        Look {
                            color: s.color.clone(),
                            theme: s.theme.clone().flatten(),
                            follow_site: s.follow_site,
                        },
                        Some(text),
                    )
                }
                None => {
                    let (color, theme) = bay_state::store::unused_space_look(&b.spaces);
                    (
                        b.unused_space_icon(&b.spaces),
                        Look {
                            color,
                            theme: Some(theme),
                            follow_site: None,
                        },
                        None,
                    )
                }
            }
        };
        if let Some(text) = text {
            name.update(cx, |field, cx| field.set_text(text, cx));
        }
        let step = match (&space, at_look) {
            (Some(_), true) => Step::Look,
            (Some(_), false) => Step::Name,
            (None, _) => Step::Start,
        };
        let harmony = default_harmony(look.theme.as_ref().map_or(1, |t| t.colors.len()));
        let focus = cx.focus_handle();
        let field = name.focus_handle(cx);
        window.focus(if step == Step::Name { &field } else { &focus }, cx);
        Self {
            shell,
            window_id,
            space,
            step,
            take: false,
            name,
            icon,
            picking_icon: false,
            look,
            harmony,
            shared: true,
            page: 0,
            focus,
        }
    }

    fn go(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = step;
        if step == Step::Name {
            window.focus(&self.name.focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let w = self.window_id.clone();
        self.shell.update(cx, |shell, cx| {
            if shell
                .edit_space
                .as_ref()
                .is_some_and(|(win, _, _)| *win == w)
            {
                shell.edit_space = None;
            }
            shell.changed(cx);
        });
    }

    fn on_close(&mut self, _: &Close, _: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
    }

    fn on_submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        match (self.step, &self.space) {
            (Step::Name, None) => self.go(Step::Look, window, cx),
            (Step::Look, None) => self.go(Step::SignIns, window, cx),
            (Step::SignIns, None) => self.create(cx),
            (_, Some(_)) => self.save(cx),
            (Step::Start, None) => self.go(Step::Name, window, cx),
        }
    }

    fn typed_name(&self, cx: &App) -> String {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            "Untitled".to_owned()
        } else {
            name
        }
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let (name, icon, look, take, shared, w) = (
            self.typed_name(cx),
            self.icon.clone(),
            self.look.clone(),
            self.take,
            self.shared,
            self.window_id.clone(),
        );
        update_store(&self.shell, cx, |b| {
            let from = b.windows.get(&w).map(|win| win.space_id.clone());
            let tab = take
                .then(|| b.active_tab_id(&w, None))
                .flatten()
                .filter(|t| {
                    b.tabs
                        .get(t)
                        .is_some_and(|t| !t.url.is_empty() && !t.pinned_page())
                });
            let id = b.create_space(
                &name,
                Some(&look.color),
                Some(look.theme.clone()),
                Some(&icon),
                shared.then_some(from.as_deref()).flatten(),
            );
            if let Some(follow) = look.follow_site {
                b.update_space(
                    &id,
                    SpacePatch {
                        follow_site: Some(follow),
                        ..Default::default()
                    },
                );
            }
            if let Some(tab) = tab {
                b.move_tab_to_space(&tab, &id, Some(&w));
            }
            b.switch_space(&w, &id);
        });
        self.close(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(space) = self.space.clone() else {
            return;
        };
        let (name, icon, look, w) = (
            self.typed_name(cx),
            self.icon.clone(),
            self.look.clone(),
            self.window_id.clone(),
        );
        update_store(&self.shell, cx, |b| {
            b.record_sidebar_edit(Some(&w), |b| {
                b.update_space(
                    &space,
                    SpacePatch {
                        name: Some(name),
                        icon: Some(icon),
                        color: Some(look.color),
                        theme: Some(look.theme),
                        follow_site: look.follow_site,
                        ..Default::default()
                    },
                )
            })
        });
        self.close(cx);
    }

    /// The look the window previews while it's being chosen.
    pub fn preview(&self) -> Option<(String, Option<SpaceTheme>, Option<bool>)> {
        (self.step == Step::Look).then(|| {
            (
                self.look.color.clone(),
                self.look.theme.clone(),
                self.look.follow_site,
            )
        })
    }

    fn colors(&self) -> Vec<String> {
        match &self.look.theme {
            Some(t) if !t.colors.is_empty() => t.colors.clone(),
            _ => vec![
                SPACE_COLORS
                    .iter()
                    .find(|(id, _, _)| *id == self.look.color)
                    .map_or("#C07A98", |(_, _, s)| s)
                    .to_owned(),
            ],
        }
    }

    fn set_colors(&mut self, colors: Vec<String>, cx: &mut Context<Self>) {
        let (intensity, grain) = self
            .look
            .theme
            .as_ref()
            .map_or((DEFAULT_INTENSITY, DEFAULT_GRAIN), |t| {
                (t.intensity.0, t.grain.0)
            });
        self.look.theme = Some(space_theme(colors, intensity, grain));
        cx.notify();
        self.shell.update(cx, |_, cx| cx.notify());
    }

    fn arrange(&mut self, first: String, h: Harmony, cx: &mut Context<Self>) {
        self.harmony = h;
        self.set_colors(harmonize(&first, h), cx);
    }

    fn set_dial(&mut self, intensity: Option<f64>, grain: Option<f64>, cx: &mut Context<Self>) {
        let colors = self.colors();
        let t = self
            .look
            .theme
            .get_or_insert_with(|| space_theme(colors, DEFAULT_INTENSITY, DEFAULT_GRAIN));
        if let Some(i) = intensity {
            t.intensity = JsNumber((i * 100.).round() / 100.);
        }
        if let Some(g) = grain {
            t.grain = JsNumber((g * 100.).round() / 100.);
        }
        cx.notify();
        self.shell.update(cx, |_, cx| cx.notify());
    }

    // MARK: Drawing

    fn header(&self, title: &str, back: bool, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, symbol: &'static str, label: &'static str| {
            div()
                .id(id)
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .role(Role::Button)
                .aria_label(label)
                .hover(|b| b.bg(color(&theme.tab_hover)))
                .child(
                    Icon::new(symbol)
                        .size(13.)
                        .weight(600)
                        .color(color(&theme.text_secondary)),
                )
        };
        div()
            .mb(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .when(back, |d| {
                d.child(
                    button("space-back", "chevron.left", "Back").on_click(cx.listener(
                        |this, _, window, cx| {
                            let to = match this.step {
                                Step::SignIns => Step::Look,
                                Step::Look => Step::Name,
                                _ => Step::Start,
                            };
                            this.go(to, window, cx);
                        },
                    )),
                )
            })
            .child(
                div()
                    .flex_1()
                    .text_size(px(18.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(SharedString::from(title.to_owned())),
            )
            .child(
                button("space-close", "xmark", "Close")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
    }

    fn tile(theme: &Theme) -> gpui::Rgba {
        if theme.dark {
            gpui::rgba(0xffffff0f)
        } else {
            gpui::rgba(0x0000000a)
        }
    }

    fn primary(id: &'static str, title: &str, theme: &Theme) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(34.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .bg(color(&theme.go_button))
            .text_color(color(&theme.go_button_text))
            .text_size(px(13.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .role(Role::Button)
            .hover(|b| b.opacity(0.92))
            .child(SharedString::from(title.to_owned()))
    }

    fn card(&self, big: bool, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let name = self.name.read(cx).text().trim().to_owned();
        let emoji: Vec<AnyElement> = if self.picking_icon {
            SPACE_EMOJI
                .iter()
                .map(|e| {
                    let chosen = *e == self.icon;
                    let pick = (*e).to_owned();
                    div()
                        .id(SharedString::from(format!("emoji:{e}")))
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.))
                        .text_size(px(18.))
                        .when(chosen, |d| d.bg(Self::tile(theme)))
                        .hover(|d| d.bg(Self::tile(theme)))
                        .role(Role::Button)
                        .aria_label(SharedString::from(pick.clone()))
                        .child(SharedString::from(pick.clone()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.icon.clone_from(&pick);
                            this.picking_icon = false;
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect()
        } else {
            Vec::new()
        };
        let editable = self.step == Step::Name;
        div()
            .rounded(px(14.))
            .bg(Self::tile(theme))
            .p(px(if big { 14. } else { 10. }))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .when(big, |d| d.flex_col())
                    .when(!big, |d| d.items_center())
                    .gap(px(10.))
                    .child(
                        div()
                            .id("space-icon")
                            .size(px(if big { 48. } else { 26. }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .when(big, |d| d.bg(Self::tile(theme)))
                            .text_size(px(if big { 24. } else { 18. }))
                            .role(Role::Button)
                            .aria_label("Change Icon")
                            .child(SharedString::from(self.icon.clone()))
                            .when(editable, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.picking_icon = !this.picking_icon;
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(if big { 20. } else { 15. }))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(color(if name.is_empty() {
                                &theme.text_tertiary
                            } else {
                                &theme.text_primary
                            }))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(if name.is_empty() {
                                "Untitled".to_owned()
                            } else {
                                name
                            })),
                    ),
            )
            .when(!emoji.is_empty(), |d| {
                d.child(div().flex().flex_wrap().children(emoji))
            })
            .into_any_element()
    }

    fn choice(
        id: &'static str,
        symbol: &'static str,
        title: &str,
        subtitle: &str,
        theme: &Theme,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(14.))
            .bg(Self::tile(theme))
            .hover(|d| d.opacity(0.9))
            .role(Role::Button)
            .aria_label(SharedString::from(title.to_owned()))
            .child(
                div()
                    .size(px(36.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(Self::tile(theme))
                    .child(
                        Icon::new(symbol)
                            .size(15.)
                            .weight(500)
                            .color(color(&theme.text_primary)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(SharedString::from(title.to_owned())),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(subtitle.to_owned())),
                    ),
            )
            .child(
                Icon::new("chevron.right")
                    .size(11.)
                    .weight(600)
                    .color(color(&theme.text_tertiary)),
            )
    }

    fn option(
        id: &'static str,
        title: &str,
        subtitle: &str,
        on: bool,
        theme: &Theme,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .p(px(12.))
            .flex()
            .gap(px(10.))
            .rounded(px(12.))
            .bg(Self::tile(theme))
            .border(px(if on { 2. } else { 0. }))
            .border_color(color(&theme.accent))
            .role(Role::RadioButton)
            .aria_label(SharedString::from(title.to_owned()))
            .child(
                div()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(SharedString::from(title.to_owned())),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(subtitle.to_owned())),
                    ),
            )
    }

    /// The colour wheel (ThemeEditor's ColorField): hue round the centre, lightness out from it; the first colour's dot
    /// drags and the others follow it in the harmony.
    fn wheel(&self, width: f32, theme_ui: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (cx0, cy0) = (width / 2., FIELD_HEIGHT / 2.);
        let radius = cx0.min(cy0) - 6.;
        // The wheel painted cell by cell: round the centre the hue, out from it the lightness; outside it, dimmed.
        let field = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let cell = width / WHEEL_STEPS as f32;
                let rows = (FIELD_HEIGHT / cell).ceil() as usize;
                for row in 0..rows {
                    for col in 0..WHEEL_STEPS {
                        let (x, y) = (col as f32 * cell + cell / 2., row as f32 * cell + cell / 2.);
                        let (dx, dy) = (x - cx0, y - cy0);
                        let distance = ((dx * dx + dy * dy).sqrt() / radius).min(1.);
                        let angle = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.);
                        let mut fill: gpui::Hsla =
                            color(&wheel_color(angle as f64, distance as f64)).into();
                        if distance >= 1. {
                            fill = fill.opacity(0.35);
                        }
                        let origin = bounds.origin
                            + gpui::point(px(col as f32 * cell), px(row as f32 * cell));
                        window.paint_quad(gpui::fill(
                            gpui::Bounds::new(origin, gpui::size(px(cell + 0.5), px(cell + 0.5))),
                            fill,
                        ));
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let colors = self.colors();
        let dots: Vec<AnyElement> = colors
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let (angle, distance) = wheel_position(c);
                let a = angle as f32 * std::f32::consts::TAU;
                let (x, y) = (
                    cx0 + a.cos() * distance as f32 * radius,
                    cy0 + a.sin() * distance as f32 * radius,
                );
                let size = if i == 0 { 26. } else { 16. };
                div()
                    .absolute()
                    .left(px(x - size / 2.))
                    .top(px(y - size / 2.))
                    .size(px(size))
                    .rounded_full()
                    .bg(color(c))
                    .border(px(2.5))
                    .border_color(gpui::white())
                    .shadow_md()
                    .into_any_element()
            })
            .collect();
        let schemes = [
            ("auto", "sparkles", "Automatic"),
            ("light", "sun.max", "Light"),
            ("dark", "moon", "Dark"),
        ];
        let appearance = self
            .shell
            .read(cx)
            .store
            .settings
            .str("appearance")
            .unwrap_or("auto")
            .to_owned();
        let small = |id: SharedString, symbol: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(if on {
                    gpui::rgba(0x000000a0)
                } else {
                    gpui::rgba(0x00000059)
                })
                .role(Role::Button)
                .aria_label(label)
                .child(
                    Icon::new(symbol)
                        .size(12.)
                        .weight(600)
                        .color(gpui::white().into()),
                )
        };
        let scheme_buttons: Vec<AnyElement> = schemes
            .iter()
            .map(|(mode, symbol, label)| {
                let mode = (*mode).to_owned();
                small(
                    SharedString::from(format!("scheme:{mode}")),
                    symbol,
                    label,
                    appearance == mode,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let m = mode.clone();
                    update_store(&this.shell, cx, |b| {
                        b.update_settings([("appearance".to_owned(), serde_json::json!(m))])
                    });
                    crate::app::set_appearance(&mode);
                }))
                .into_any_element()
            })
            .collect();
        let count = colors.len();
        let _ = theme_ui;
        div()
            .id("theme-wheel")
            .relative()
            .w(px(width))
            .h(px(FIELD_HEIGHT))
            .rounded(px(14.))
            .overflow_hidden()
            .child(field)
            .children(dots)
            .on_drag(WheelDrag { width, radius }, |_, _, _, cx| {
                cx.new(|_| crate::card::NoPreview)
            })
            .on_drag_move::<WheelDrag>(cx.listener(
                |this, event: &DragMoveEvent<WheelDrag>, _, cx| {
                    let WheelDrag { width, radius } = *event.drag(cx);
                    let local = event.event.position - event.bounds.origin;
                    this.place_first(f32::from(local.x), f32::from(local.y), width, radius, cx);
                },
            ))
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .gap(px(4.))
                    .children(scheme_buttons),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(8.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .gap(px(4.))
                    .child(
                        small("theme-minus".into(), "minus", "Remove Colour", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let colors = this.colors();
                                if colors.len() > 1 {
                                    let h = harmony_after_removing(this.harmony, colors.len() - 1);
                                    this.arrange(colors[0].clone(), h, cx);
                                }
                            }),
                        ),
                    )
                    .child(
                        small("theme-plus".into(), "plus", "Add Colour", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let colors = this.colors();
                                if colors.len() < MAX_THEME_COLORS {
                                    this.arrange(
                                        colors[0].clone(),
                                        default_harmony(colors.len() + 1),
                                        cx,
                                    );
                                }
                            }),
                        ),
                    )
                    .when(count > 1, |d| {
                        d.child(
                            small(
                                "theme-harmony".into(),
                                "arrow.triangle.2.circlepath",
                                "Next Harmony",
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let colors = this.colors();
                                    let h = next_harmony(this.harmony, colors.len());
                                    this.arrange(colors[0].clone(), h, cx);
                                },
                            )),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The first colour moved to the wheel's point (`x`, `y`): the others follow in the harmony.
    fn place_first(&mut self, x: f32, y: f32, width: f32, radius: f32, cx: &mut Context<Self>) {
        let (cx0, cy0) = (width / 2., FIELD_HEIGHT / 2.);
        let (dx, dy) = (x - cx0, y - cy0);
        let distance = ((dx * dx + dy * dy).sqrt() / radius).min(1.);
        let angle = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.);
        let first = wheel_color(angle as f64, distance as f64);
        let h = self.harmony;
        self.look.follow_site = Some(false);
        self.arrange(first, h, cx);
    }

    fn swatches(&self, width: f32, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let per_page = (((width - 48.) / (SWATCH + 7.)).floor() as usize).clamp(4, 9);
        let all: Vec<(String, Option<String>, Vec<String>)> = SPACE_COLORS
            .iter()
            .map(|(id, name, swatch)| {
                (
                    (*name).to_owned(),
                    Some((*id).to_owned()),
                    vec![(*swatch).to_owned()],
                )
            })
            .chain(THEME_PRESETS.iter().map(|(name, colors)| {
                (
                    (*name).to_owned(),
                    None,
                    colors.iter().map(|c| (*c).to_owned()).collect(),
                )
            }))
            .collect();
        let pages = all.len().div_ceil(per_page);
        let page = self.page.min(pages.saturating_sub(1));
        let shown: Vec<AnyElement> = all
            .iter()
            .skip(page * per_page)
            .take(per_page)
            .map(|(name, preset, colors)| {
                let chosen = match preset {
                    Some(c) => self.look.theme.is_none() && self.look.color == *c,
                    None => self
                        .look
                        .theme
                        .as_ref()
                        .is_some_and(|t| t.colors == *colors),
                };
                let (preset, colors) = (preset.clone(), colors.clone());
                let fill = colors.first().cloned().unwrap_or_default();
                let second = colors.get(1).cloned();
                div()
                    .id(SharedString::from(format!("swatch:{name}")))
                    .size(px(SWATCH))
                    .rounded_full()
                    .bg(color(&fill))
                    .when_some(second, |d, s| d.border(px(4.)).border_color(color(&s)))
                    .when(chosen, |d| {
                        d.border(px(2.)).border_color(color(&theme.text_primary))
                    })
                    .role(Role::Button)
                    .aria_label(SharedString::from(name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match &preset {
                            Some(c) => {
                                this.look.color.clone_from(c);
                                this.look.theme = None;
                            }
                            None => {
                                let (i, g) = this
                                    .look
                                    .theme
                                    .as_ref()
                                    .map_or((DEFAULT_INTENSITY, DEFAULT_GRAIN), |t| {
                                        (t.intensity.0, t.grain.0)
                                    });
                                this.look.theme = Some(space_theme(colors.clone(), i, g));
                            }
                        }
                        this.harmony = default_harmony(this.colors().len());
                        cx.notify();
                        this.shell.update(cx, |_, cx| cx.notify());
                    }))
                    .into_any_element()
            })
            .collect();
        let arrow = |id: &'static str, symbol: &'static str, enabled: bool| {
            div()
                .id(id)
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .role(Role::Button)
                .opacity(if enabled { 1. } else { 0.3 })
                .child(
                    Icon::new(symbol)
                        .size(10.)
                        .weight(600)
                        .color(color(&theme.text_secondary)),
                )
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                arrow("swatch-prev", "chevron.left", page > 0).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.page = this.page.saturating_sub(1);
                        cx.notify();
                    },
                )),
            )
            .child(div().flex().gap(px(7.)).children(shown))
            .child(
                arrow("swatch-next", "chevron.right", page + 1 < pages).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.page = (this.page + 1).min(pages.saturating_sub(1));
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }

    /// The intensity and grain, as two bars to drag along (ThemeEditor's wave and dial).
    fn sliders(&self, width: f32, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (intensity, grain) = self
            .look
            .theme
            .as_ref()
            .map_or((DEFAULT_INTENSITY, DEFAULT_GRAIN), |t| {
                (t.intensity.0, t.grain.0)
            });
        let bar = |id: &'static str,
                   label: &'static str,
                   value: f64,
                   intensity_bar: bool,
                   cx: &mut Context<Self>| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(color(&theme.text_secondary))
                        .child(label),
                )
                .child(
                    div()
                        .id(id)
                        .relative()
                        .h(px(14.))
                        .w(px(width))
                        .rounded_full()
                        .bg(Self::tile(theme))
                        .role(Role::Slider)
                        .aria_label(label)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(width * value as f32))
                                .rounded_full()
                                .bg(color(&theme.accent)),
                        )
                        .on_drag(
                            SliderDrag {
                                intensity: intensity_bar,
                                width,
                            },
                            |_, _, _, cx| cx.new(|_| crate::card::NoPreview),
                        )
                        .on_drag_move::<SliderDrag>(cx.listener(
                            |this, event: &DragMoveEvent<SliderDrag>, _, cx| {
                                let SliderDrag { intensity, width } = *event.drag(cx);
                                let x = f32::from(event.event.position.x - event.bounds.origin.x);
                                let value = (x / width).clamp(0., 1.) as f64;
                                if intensity {
                                    this.set_dial(Some(value), None, cx);
                                } else {
                                    this.set_dial(None, Some(value), cx);
                                }
                            },
                        )),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(bar("theme-intensity", "Intensity", intensity, true, cx))
            .child(bar("theme-grain", "Grain", grain, false, cx))
            .into_any_element()
    }
}

impl SpacePanel {
    /// "Take the site's color" (ThemeEditor's SiteColorRow): a page with a colour of its own tints the window. On by
    /// default for a preset colour, off for a theme of its own.
    fn site_color(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let on = self
            .look
            .follow_site
            .unwrap_or_else(|| self.look.theme.as_ref().is_none_or(|t| t.colors.is_empty()));
        let track = if on {
            color(&theme.accent)
        } else {
            Self::tile(theme)
        };
        div()
            .mt(px(6.))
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
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_primary))
                            .child("Take the site\u{2019}s color"),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(11.5))
                            .text_color(color(&theme.text_secondary))
                            .child("Pages that have one tint the window."),
                    ),
            )
            .child(
                div()
                    .id("theme-site-color")
                    .flex_none()
                    .w(px(32.))
                    .h(px(18.))
                    .p(px(2.))
                    .rounded_full()
                    .bg(track)
                    .flex()
                    .when(on, |d| d.justify_end())
                    .role(Role::Switch)
                    .aria_label("Take the site\u{2019}s color")
                    .aria_toggled(if on {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .child(
                        div()
                            .size(px(14.))
                            .rounded_full()
                            .bg(gpui::white())
                            .shadow_sm(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.look.follow_site = Some(!on);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct WheelDrag {
    width: f32,
    radius: f32,
}

#[derive(Clone, Copy)]
struct SliderDrag {
    intensity: bool,
    width: f32,
}

impl Focusable for SpacePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SpacePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (theme, sidebar_width, right) = {
            let shell = self.shell.read(cx);
            let b = &shell.store;
            let dark = matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            );
            let look = bay_theme::LookInputs {
                app_dark: dark,
                preview: self.preview(),
                ..Default::default()
            };
            let theme =
                bay_theme::theme_for(&bay_theme::theme_key(b, Some(&self.window_id), None, &look));
            let width = b
                .settings
                .value("sidebarWidth")
                .and_then(|v| v.as_f64())
                .unwrap_or(228.) as f32;
            (
                theme,
                width,
                b.settings.str("sidebarPosition") == Some("right"),
            )
        };
        let placeholder = color(&theme.placeholder);
        self.name
            .update(cx, |field, cx| field.style(placeholder.into(), 15., cx));
        let width = (sidebar_width - 12.).max(220.);
        let inner = width - PAD * 2.;
        let editing = self.space.is_some();
        let title = match self.step {
            Step::Look => "Look",
            Step::SignIns => "Sign-ins",
            _ if editing => "Edit Space",
            _ => "New Space",
        };
        let back = !matches!(self.step, Step::Start) && !(editing && self.step == Step::Name);
        let header = self.header(title, back, &theme, cx);
        let body: AnyElement = match self.step {
            Step::Start => {
                let tab = {
                    let b = &self.shell.read(cx).store;
                    b.active_tab_id(&self.window_id, None)
                        .and_then(|id| b.tabs.get(&id))
                        .filter(|t| !t.url.is_empty() && !t.pinned_page())
                        .map(crate::sidebar::tab_title)
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        Self::choice(
                            "space-empty",
                            "plus",
                            "Empty Space",
                            "Starts with a clean row of tabs.",
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.take = false;
                            this.go(Step::Name, window, cx);
                        })),
                    )
                    .when_some(tab, |d, title| {
                        d.child(
                            Self::choice(
                                "space-take",
                                "arrow.up.right",
                                "Take This Tab",
                                &format!("{title} moves into it."),
                                &theme,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.take = true;
                                    this.go(Step::Name, window, cx);
                                },
                            )),
                        )
                    })
                    .into_any_element()
            }
            Step::Name => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.card(true, &theme, cx))
                .child(
                    div()
                        .h(px(42.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(12.))
                        .border(px(1.))
                        .border_color(if theme.dark {
                            gpui::rgba(0xffffff24)
                        } else {
                            gpui::rgba(0x0000001f)
                        })
                        .bg(if theme.dark {
                            gpui::rgba(0x00000033)
                        } else {
                            gpui::rgba(0xffffffff)
                        })
                        .child(div().flex_1().child(self.name.clone())),
                )
                .child(
                    Self::primary(
                        "space-continue",
                        if editing { "Next: Look" } else { "Continue" },
                        &theme,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.go(Step::Look, window, cx))),
                )
                .when(editing, |d| {
                    d.child(
                        Self::primary("space-done", "Done", &theme)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                })
                .into_any_element(),
            Step::Look => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.card(false, &theme, cx))
                .child(self.wheel(inner, &theme, cx))
                .child(self.swatches(inner, &theme, cx))
                .child(self.sliders(inner, &theme, cx))
                .child(self.site_color(&theme, cx))
                .child(if editing {
                    Self::primary("space-done", "Done", &theme)
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                        .into_any_element()
                } else {
                    Self::primary("space-continue", "Continue", &theme)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.go(Step::SignIns, window, cx)),
                        )
                        .into_any_element()
                })
                .into_any_element(),
            Step::SignIns => {
                let from = {
                    let b = &self.shell.read(cx).store;
                    b.windows
                        .get(&self.window_id)
                        .and_then(|w| b.spaces.get(&w.space_id))
                        .map_or("your other spaces".to_owned(), |s| s.name.clone())
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.card(false, &theme, cx))
                    .child(
                        Self::option(
                            "signins-shared",
                            "Shared Sign-ins",
                            &format!(
                                "Signed in wherever {from} is: the same logins and passwords."
                            ),
                            self.shared,
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.shared = true;
                            cx.notify();
                        })),
                    )
                    .child(
                        Self::option(
                            "signins-own",
                            "Its Own Sign-ins",
                            "Starts signed out, with cookies, history and passwords of its own.",
                            !self.shared,
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.shared = false;
                            cx.notify();
                        })),
                    )
                    .child(div().h(px(4.)))
                    .child(
                        Self::primary("space-create", "Create Space", &theme)
                            .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                    )
                    .into_any_element()
            }
        };
        let left = if right {
            f32::from(window.viewport_size().width) - sidebar_width + 6.
        } else {
            6.
        };
        deferred(
            div()
                .absolute()
                .bottom(px(43.))
                .left(px(left))
                .w(px(width))
                .key_context("SpacePanel")
                .track_focus(&self.focus)
                .on_action(cx.listener(Self::on_close))
                .on_action(cx.listener(Self::on_submit))
                .occlude()
                .child(
                    GlassPanel::new(&theme).radius(22.).child(
                        div()
                            .p(px(PAD))
                            .text_color(color(&theme.text_primary))
                            .child(header)
                            .child(body),
                    ),
                )
                .with_animation(
                    "space-panel-in",
                    gpui::Animation::new(std::time::Duration::from_millis(180))
                        .with_easing(gpui::ease_in_out),
                    |d, t| d.opacity(t).mb(px((1. - t) * -10.)),
                )
                .into_any_element(),
        )
        .with_priority(2)
    }
}
