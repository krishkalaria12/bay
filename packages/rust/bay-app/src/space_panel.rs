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
    default_harmony, harmonize, harmony_after_removing, next_harmony, wheel_color,
};
use bay_widgets::text_input::TextInput;
use bay_widgets::{Icon, color};
use gpui::{
    AnimationExt, AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyBinding, Role,
    SharedString, Stateful, Window, actions, deferred, div, prelude::*, px,
};

use crate::app::{Shell, update_store};

mod dev;
mod field;
mod look_controls;
pub use dev::{describe, run as dev};

actions!(space_panel, [Close, Submit]);

const PAD: f32 = 12.;
const SWATCH: f32 = 18.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some("SpacePanel")),
        KeyBinding::new("enter", Submit, Some("SpacePanel")),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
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
    look_only: bool,
    back: bool,
    step_version: usize,
    opened: std::time::Instant,
    closing: bool,
    close_from: f32,
    bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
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
        let look_only = space.is_some() && at_look;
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
            look_only,
            back: false,
            step_version: 0,
            opened: std::time::Instant::now(),
            closing: false,
            close_from: 1.,
            bounds: Default::default(),
        }
    }

    fn go(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.back = step < self.step;
        self.step_version += 1;
        self.picking_icon = false;
        self.step = step;
        if step == Step::Name {
            window.focus(&self.name.focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if self.look_only || cx.reduce_motion() {
            return self.finish_close(cx);
        }
        self.close_from = 1. - (1. - (self.opened.elapsed().as_secs_f32() / 0.170).min(1.)).powi(3);
        self.closing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(119))
                .await;
            let _ = this.update(cx, |this, cx| this.finish_close(cx));
        })
        .detach();
    }

    fn finish_close(&mut self, cx: &mut Context<Self>) {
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
        if self.look_only || self.closing {
            return;
        }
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
        if self.closing {
            return;
        }
        let (name, icon, look, take, shared, w) = (
            self.typed_name(cx),
            self.icon.clone(),
            self.look.clone(),
            self.take,
            self.shared,
            self.window_id.clone(),
        );
        let mut transfer = None;
        update_store(&self.shell, cx, |b| {
            let from = b.windows.get(&w).map(|win| win.space_id.clone());
            let tab = take
                .then(|| b.active_tab_id(&w, None))
                .flatten()
                .filter(|t| {
                    b.tabs
                        .get(t)
                        .is_some_and(|t| !t.url.is_empty() && !t.pinned && !t.pinned_page())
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
                transfer = Some((tab, id.clone()));
            }
            b.switch_space(&w, &id);
        });
        self.close(cx);
        if let Some((tab, space)) = transfer {
            crate::prompts::move_tab_to_space(&tab, &space, &w, cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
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
        (self.step == Step::Look && !self.closing).then(|| {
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

    fn changed_look(&self, cx: &mut Context<Self>) {
        if self.look_only
            && let Some(space) = &self.space
        {
            let (space, look) = (space.clone(), self.look.clone());
            update_store(&self.shell, cx, |b| {
                b.record_sidebar_edit(Some(&self.window_id), |b| {
                    b.update_space(
                        &space,
                        SpacePatch {
                            color: Some(look.color),
                            theme: Some(look.theme),
                            follow_site: look.follow_site,
                            ..Default::default()
                        },
                    )
                })
            });
        } else {
            self.shell.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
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
        self.changed_look(cx);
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
            t.intensity = JsNumber(i);
        }
        if let Some(g) = grain {
            t.grain = JsNumber(g);
        }
        self.changed_look(cx);
    }

    // MARK: Drawing

    fn header(&self, title: &str, back: bool, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, symbol: &'static str, label: &'static str| {
            div()
                .id(id)
                .map(|d| crate::motion::probe::track(id.to_string(), d))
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
                    .when(self.step == Step::Start, |d| d.ml(px(4.)))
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

    fn tile_hover(theme: &Theme) -> gpui::Rgba {
        color(if theme.dark {
            "rgba(255,255,255,0.1)"
        } else {
            "rgba(0,0,0,0.07)"
        })
    }

    fn primary(id: &'static str, title: &str, theme: &Theme) -> Stateful<Div> {
        div()
            .id(id)
            .map(|d| crate::motion::probe::track(id.to_string(), d))
            .h(px(44.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(13.))
            .bg(color(if theme.dark { "#EDEDED" } else { "#1C1C1E" }))
            .text_color(color(if theme.dark { "#1C1C1E" } else { "#FFFFFF" }))
            .text_size(px(15.))
            .font_weight(gpui::FontWeight::BOLD)
            .role(Role::Button)
            .active(|b| b.opacity(0.8))
            .child(SharedString::from(title.to_owned()))
    }

    fn card(&self, big: bool, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let name = self.name.read(cx).text().trim().to_owned();
        let editable = self.step == Step::Name;
        div()
            .rounded(px(14.))
            .bg(Self::tile(theme))
            .p(px(if big { 14. } else { 10. }))
            .child(
                div()
                    .flex()
                    .when(big, |d| d.flex_col())
                    .when(!big, |d| d.items_center())
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .when(big, |d| d.w_full())
                            .child(
                                div()
                                    .id("space-icon")
                                    .map(|d| crate::motion::probe::track("space-icon", d))
                                    .size(px(if big { 48. } else { 26. }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .when(big, |d| d.bg(Self::tile_hover(theme)))
                                    .text_size(px(if big { 24. } else { 18. }))
                                    .role(Role::Button)
                                    .aria_label("Change Icon")
                                    .child(SharedString::from(self.icon.clone()))
                                    .when(editable, |d| {
                                        d.tooltip(bay_widgets::tooltip("Change icon")).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.picking_icon = !this.picking_icon;
                                                cx.notify();
                                            }),
                                        )
                                    }),
                            )
                            .when(big, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(color(&theme.text_secondary))
                                        .child(if self.take { "1 tab" } else { "No tabs yet" }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(if big { 20. } else { 15. }))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(color(if name.is_empty() {
                                &theme.text_tertiary
                            } else {
                                &theme.text_primary
                            }))
                            .truncate()
                            .child(SharedString::from(if name.is_empty() {
                                "Untitled".to_owned()
                            } else {
                                name
                            })),
                    ),
            )
            .when(self.picking_icon && editable, |d| {
                d.child(
                    div()
                        .mt(px(10.))
                        .flex()
                        .flex_wrap()
                        .children(SPACE_EMOJI.iter().map(|emoji| {
                            let pick = (*emoji).to_owned();
                            div()
                                .id(SharedString::from(format!("emoji:{emoji}")))
                                .size(px(30.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(18.))
                                .when(*emoji == self.icon, |d| d.bg(Self::tile_hover(theme)))
                                .role(Role::Button)
                                .aria_label(SharedString::from(pick.clone()))
                                .child(SharedString::from(pick.clone()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.icon.clone_from(&pick);
                                    this.picking_icon = false;
                                    cx.notify();
                                }))
                        })),
                )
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
            .map(|d| crate::motion::probe::track(id.to_string(), d))
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(14.))
            .bg(Self::tile(theme))
            .hover(|d| d.bg(Self::tile_hover(theme)))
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
                    .bg(Self::tile_hover(theme))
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
                            .mt(px(1.))
                            .text_size(px(12.5))
                            .line_height(px(16.))
                            .line_clamp(2)
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(subtitle.to_owned())),
                    ),
            )
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new("chevron.right")
                            .size(11.)
                            .weight(600)
                            .color(color(&theme.text_tertiary)),
                    ),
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
            .map(|d| crate::motion::probe::track(id.to_string(), d))
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(14.))
            .bg(Self::tile(theme))
            .hover(|d| d.bg(Self::tile_hover(theme)))
            .role(Role::RadioButton)
            .aria_toggled(if on {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .aria_label(SharedString::from(title.to_owned()))
            .child(
                div()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(SharedString::from(title.to_owned())),
                    )
                    .child(
                        div()
                            .mt(px(1.))
                            .text_size(px(12.5))
                            .line_height(px(16.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(subtitle.to_owned())),
                    ),
            )
            .child(
                div()
                    .size(px(24.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!on, |d| {
                        d.border(px(1.5)).border_color(color(&theme.text_tertiary))
                    })
                    .when(on, |d| {
                        d.bg(color(if theme.dark { "#F2F2F2" } else { "#1C1C1E" }))
                            .child(
                                Icon::new("checkmark")
                                    .size(11.)
                                    .weight(700)
                                    .color(color(if theme.dark { "#1C1C1E" } else { "#FFFFFF" })),
                            )
                    }),
            )
    }

    /// The colour wheel (ThemeEditor's ColorField): hue round the centre, lightness out from it; the first colour's dot
    /// drags and the others follow it in the harmony.
    fn wheel(&self, width: f32, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let appearance = self
            .shell
            .read(cx)
            .store
            .settings
            .str("appearance")
            .unwrap_or("auto")
            .to_owned();
        let count = self.colors().len();
        let schemes = [
            ("auto", "sparkles", "Automatic"),
            ("light", "sun.max", "Light"),
            ("dark", "moon", "Dark"),
        ];
        div()
            .relative()
            .child(self.field(width, theme.dark, cx))
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .gap(px(4.))
                    .children(schemes.into_iter().map(|(mode, symbol, label)| {
                        Self::look_icon(
                            format!("scheme:{mode}").into(),
                            symbol,
                            label,
                            appearance == mode,
                            false,
                            false,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            update_store(&this.shell, cx, |b| {
                                b.update_settings([(
                                    "appearance".to_owned(),
                                    serde_json::json!(mode),
                                )])
                            });
                            crate::app::set_appearance(mode);
                        }))
                        .into_any_element()
                    })),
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
                        Self::look_icon(
                            "theme-minus".into(),
                            "minus",
                            "Remove Colour",
                            false,
                            false,
                            count <= 1,
                            theme,
                        )
                        .when(count > 1, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                let colors = this.colors();
                                this.arrange(
                                    colors[0].clone(),
                                    harmony_after_removing(this.harmony, colors.len() - 1),
                                    cx,
                                );
                            }))
                        }),
                    )
                    .child(
                        Self::look_icon(
                            "theme-plus".into(),
                            "plus",
                            "Add Colour",
                            false,
                            false,
                            count >= MAX_THEME_COLORS,
                            theme,
                        )
                        .when(count < MAX_THEME_COLORS, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                let colors = this.colors();
                                this.arrange(
                                    colors[0].clone(),
                                    default_harmony(colors.len() + 1),
                                    cx,
                                );
                            }))
                        }),
                    )
                    .child(
                        Self::look_icon(
                            "theme-harmony".into(),
                            "dice",
                            "Change Harmony",
                            false,
                            false,
                            count < 2,
                            theme,
                        )
                        .when(count > 1, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                let colors = this.colors();
                                this.arrange(
                                    colors[0].clone(),
                                    next_harmony(this.harmony, colors.len()),
                                    cx,
                                );
                            }))
                        }),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn look_icon(
        id: SharedString,
        symbol: &'static str,
        label: &'static str,
        on: bool,
        narrow: bool,
        disabled: bool,
        theme: &Theme,
    ) -> Stateful<Div> {
        let hover = color(&theme.row_hover);
        div()
            .id(id.clone())
            .map(|d| crate::motion::probe::track(id.to_string(), d))
            .w(px(if narrow { 16. } else { 26. }))
            .h(px(26.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .when(on, |d| {
                d.bg(color(if theme.dark { "#FFFFFF1F" } else { "#0000001A" }))
            })
            .opacity(if disabled {
                0.3
            } else if on {
                1.
            } else {
                0.6
            })
            .when(!disabled, |d| {
                d.hover(move |s| {
                    if on {
                        s.opacity(1.)
                    } else {
                        s.opacity(1.).bg(hover)
                    }
                })
            })
            .role(Role::Button)
            .aria_label(label)
            .tooltip(bay_widgets::tooltip(label))
            .child(
                Icon::new(symbol)
                    .size(12.)
                    .weight(600)
                    .color(color(&theme.text_primary)),
            )
    }

    fn controls(&self, width: f32, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(self.wheel(width, theme, cx))
            .child(div().mt(px(12.)).child(self.swatches(width, theme, cx)))
            .child(
                div()
                    .mt(px(10.))
                    .child(self.look_controls(width, theme, cx)),
            )
            .child(self.site_color(theme, cx))
            .into_any_element()
    }

    /// The first colour moved to the wheel's point (`x`, `y`): the others follow in the harmony.
    fn place_first(&mut self, x: f32, y: f32, width: f32, radius: f32, cx: &mut Context<Self>) {
        let (cx0, cy0) = (width / 2., width * 236. / 268. / 2.);
        let (dx, dy) = (x - cx0, y - cy0);
        let distance = ((dx * dx + dy * dy).sqrt() / radius).min(1.);
        let angle = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.);
        let first = wheel_color(angle as f64, distance as f64);
        let h = self.harmony;
        self.arrange(first, h, cx);
    }

    fn swatches(&self, width: f32, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let per_page = (((width - 48.) / (SWATCH + 7.)).floor() as usize).clamp(4, 9);
        let all: Vec<(String, Option<String>, Vec<String>)> = SPACE_COLORS
            .iter()
            .filter(|(id, _, _)| *id == "plum")
            .chain(SPACE_COLORS.iter().filter(|(id, _, _)| *id != "plum"))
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
            .chain(
                crate::plugins::active()
                    .into_iter()
                    .flat_map(|p| p.contributes.themes)
                    .map(|t| (t.name, None, t.colors)),
            )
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
                let dot = field::swatch(&colors.iter().map(String::as_str).collect::<Vec<_>>());
                div()
                    .id(SharedString::from(format!("swatch:{name}")))
                    .map(|d| crate::motion::probe::track(format!("swatch:{name}"), d))
                    .size(px(SWATCH + 4.))
                    .rounded_full()
                    .p(px(2.))
                    .border(px(1.5))
                    .border_color(if chosen {
                        color(&theme.text_primary)
                    } else {
                        gpui::transparent_black().into()
                    })
                    .child(dot.size_full())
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
                        this.changed_look(cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let arrow = |id: &'static str, symbol: &'static str, enabled: bool| {
            Self::look_icon(
                id.into(),
                symbol,
                if id == "swatch-prev" {
                    "Previous Colours"
                } else {
                    "More Colours"
                },
                false,
                true,
                !enabled,
                theme,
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
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .gap(px(3.))
                    .children(shown),
            )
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
}

impl SpacePanel {
    /// "Take the site's color" (ThemeEditor's SiteColorRow): a page with a colour of its own tints the window. On by
    /// default for a preset colour, off for a theme of its own.
    fn site_color(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let on = self
            .look
            .follow_site
            .unwrap_or_else(|| self.look.theme.as_ref().is_none_or(|t| t.colors.is_empty()));
        div()
            .mt(px(14.))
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
                            .child("Take the site’s color"),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(11.5))
                            .line_height(px(15.))
                            .text_color(color(&theme.text_secondary))
                            .child("Pages that have one tint the window."),
                    ),
            )
            .child(
                crate::settings::controls::toggle("theme-site-color", on, false, theme)
                    .aria_label("Take the site’s color")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.look.follow_site = Some(!on);
                        this.changed_look(cx);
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
                contrast: crate::a11y::increase_contrast(),
                app_dark: dark,
                preview: self.preview(),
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
        let width = if self.look_only {
            296.
        } else {
            sidebar_width - 12.
        };
        let pad = if self.look_only { 14. } else { PAD };
        let inner = width - pad * 2.;
        let editing = self.space.is_some();
        let title = match self.step {
            Step::Look => "Look",
            Step::SignIns => "Sign-ins",
            _ if editing => "Edit Space",
            _ => "New Space",
        };
        let back = !matches!(self.step, Step::Start) && !(editing && self.step == Step::Name);
        let header = self.header(title, back, &theme, cx);
        let body: AnyElement =
            if self.look_only {
                self.controls(inner, &theme, cx)
            } else {
                match self.step {
                    Step::Start => {
                        let tab = {
                            let b = &self.shell.read(cx).store;
                            b.active_tab_id(&self.window_id, None)
                                .and_then(|id| b.tabs.get(&id))
                                .filter(|t| !t.url.is_empty() && !t.pinned && !t.pinned_page())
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
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.take = false;
                                        this.go(Step::Name, window, cx);
                                    },
                                )),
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
                            .on_click(
                                cx.listener(|this, _, window, cx| this.go(Step::Look, window, cx)),
                            ),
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
                        .child(self.controls(inner, &theme, cx))
                        .child(if editing {
                            Self::primary("space-done", "Done", &theme)
                                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                                .into_any_element()
                        } else {
                            Self::primary("space-continue", "Continue", &theme)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.go(Step::SignIns, window, cx)
                                }))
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
                }
            };
        let back = self.back;
        let body = if self.look_only {
            body
        } else {
            div()
                .child(body)
                .with_animation(
                    ("space-step", self.step_version),
                    gpui::Animation::new(std::time::Duration::from_millis(220))
                        .with_easing(|t| 1. - (1. - t).powi(3)),
                    move |d, t| {
                        crate::motion::probe::sample("space-step", t);
                        d.opacity(t)
                            .relative()
                            .left(px((1. - t) * if back { -18. } else { 18. }))
                    },
                )
                .into_any_element()
        };
        let sidebar_open = self
            .shell
            .read(cx)
            .store
            .windows
            .get(&self.window_id)
            .is_none_or(|w| w.sidebar_open);
        let inset = if self.look_only {
            if sidebar_open {
                sidebar_width + 10.
            } else {
                10.
            }
        } else {
            6.
        };
        let left = if right {
            f32::from(window.viewport_size().width) - inset - width
        } else {
            inset
        };
        let closing = self.closing;
        let close_from = self.close_from;
        let look_only = self.look_only;
        let bounds = self.bounds.clone();
        let panel = div()
            .absolute()
            .bottom(px(if self.look_only { 12. } else { 43. }))
            .left(px(left))
            .w(px(width))
            .key_context("SpacePanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::on_submit))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                gpui::canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .rounded(px(if self.look_only { 16. } else { 22. }))
                    .bg(color(&theme.panel))
                    .border(px(0.5))
                    .border_color(color(&theme.panel_border))
                    .shadow(vec![gpui::BoxShadow {
                        color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
                        offset: gpui::point(px(0.), px(if self.look_only { 8. } else { 10. })),
                        blur_radius: px(if self.look_only { 22. } else { 26. }),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        div()
                            .p(px(pad))
                            .line_height(gpui::relative(1.2))
                            .text_color(color(&theme.text_primary))
                            .when(!self.look_only, |d| d.child(header))
                            .child(body),
                    ),
            )
            .with_animation(
                ("space-panel", usize::from(closing)),
                gpui::Animation::new(std::time::Duration::from_millis(if closing {
                    119
                } else {
                    170
                }))
                .with_easing(move |t| {
                    if closing {
                        if t < 0.5 {
                            2. * t * t
                        } else {
                            1. - (-2. * t + 2.).powi(2) / 2.
                        }
                    } else {
                        1. - (1. - t).powi(3)
                    }
                }),
                move |d, t| {
                    let shown = if look_only {
                        1.
                    } else if closing {
                        close_from * (1. - t)
                    } else {
                        t
                    };
                    crate::motion::probe::sample("space-panel", shown);
                    d.opacity(shown).mb(px((1. - shown) * -10.))
                },
            )
            .into_any_element();
        deferred(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("space-panel-outside")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.close(cx)),
                        ),
                )
                .child(panel),
        )
        .with_priority(2)
    }
}

/// Change Icon… opens the existing space editor with its icon chooser already showing.
pub fn open_icon(shell: &Entity<Shell>, window_id: &str, space_id: &str, cx: &mut App) {
    let Some((handle, view)) = shell.read(cx).window_view(window_id, cx) else {
        return;
    };
    let (shell, window, space) = (shell.clone(), window_id.to_owned(), space_id.to_owned());
    shell.update(cx, |s, cx| {
        s.edit_space = Some((window.clone(), space.clone(), false));
        s.changed(cx);
    });
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, native, cx| {
            let _ = view.update(cx, |view, cx| {
                let panel =
                    cx.new(|cx| SpacePanel::new(shell, window, Some(space), false, native, cx));
                panel.update(cx, |p, cx| {
                    p.picking_icon = true;
                    cx.notify();
                });
                view.space_panel = Some(panel);
                cx.notify();
            });
        });
    });
}
