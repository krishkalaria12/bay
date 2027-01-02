//! New space and a space's name and look, at the sidebar's foot (spaces/NewSpace.tsx, ThemeEditor.tsx ThemeControls):
//! start empty or with the shown tab, name it and choose its emoji, choose its look on the color wheel (the window shows
//! it meanwhile), then whether it shares the current space's sign-ins. Editing a space goes straight to its name and
//! look, and Done keeps them.

use std::rc::Rc;

use bay_host::{AppHost, HostExt};
use bay_runtime::library::lists::tab_count;
use bay_runtime::motion::Tween;
use bay_state::JsNumber;
use bay_state::model::SpaceTheme;
use bay_state::store::{SPACE_EMOJI, SpacePatch};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, corner, motion, space};
use bay_theme::look::{
    DEFAULT_GRAIN, DEFAULT_INTENSITY, Harmony, MAX_THEME_COLORS, SPACE_COLORS, THEME_PRESETS,
    default_harmony, harmonize, harmony_after_removing, next_harmony, wheel_color,
};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    Button, ButtonKind, ColorDot, Field, IconButton, IconButtonSize, Row, Surface, SurfaceRole,
    Switch, group, icon_tile, ink, picture_button, solid_look, style_field, surface_presence, text,
    well,
};
use bay_widgets::{motion_probe, space_glyph};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyBinding, Role, SharedString,
    Stateful, Window, actions, deferred, div, prelude::*, px,
};

pub trait SpacePanelHost: AppHost {
    fn close_panel(&self, window: &str, cx: &mut App);
    fn set_appearance(&self, mode: &str);
    fn plugin_themes(&self) -> Vec<(String, Vec<String>)>;
}

mod dev;
mod field;
mod look_controls;
pub use dev::{describe, run as dev};

actions!(space_panel, [Close, Submit]);

/// How wide the panel is when it only edits a look, beside the sidebar.
const LOOK_WIDTH: f32 = 320.;
/// A look this wide has full-size buttons under its wheel.
const WIDE_LOOK: f32 = 240.;
/// How far the panel stands over the window's foot, clear of the sidebar's buttons there.
const FOOT: f32 = 43.;
/// How far a step's content comes from the side.
const STEP_SLIDE: f32 = space::BLOCK;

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

/// A look being chosen: a preset color, or a theme of its own; and whether it follows the page's color.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub color: String,
    pub theme: Option<SpaceTheme>,
    pub follow_site: Option<bool>,
}

pub struct SpacePanel {
    host: Rc<dyn SpacePanelHost>,
    window_id: String,
    /// The space edited, or None for a new one.
    space: Option<String>,
    step: Step,
    take: Option<String>,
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
    /// How far the step's content still has to come: 1 is a whole step from the right, -1 from the left.
    slide: Tween,
    closing: bool,
    bounds: Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
}

fn space_theme(colors: Vec<String>, intensity: f64, grain: f64) -> SpaceTheme {
    SpaceTheme {
        colors,
        intensity: JsNumber(intensity),
        grain: JsNumber(grain),
        extra: Default::default(),
    }
}

/// How a color-wheel button rearranges the harmony for the current color count.
type Rearrange = fn(Harmony, usize) -> Harmony;

impl SpacePanel {
    /// For `space` (its name and look), or a new space (`None`), `at_look` opening on its look.
    pub fn new(
        host: Rc<dyn SpacePanelHost>,
        window_id: String,
        space: Option<String>,
        at_look: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new("Name", cx));
        let (icon, look, text) = {
            let b = host.store(cx);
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
        // A control can go while the keyboard is on it, as the last page's arrow does.
        cx.on_focus_lost(window, |this, window, cx| {
            if !this.closing {
                window.focus(&this.focus, cx);
            }
        })
        .detach();
        Self {
            host,
            window_id,
            space,
            step,
            take: None,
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
            slide: Tween::still(0.),
            closing: false,
            bounds: Default::default(),
        }
    }

    /// Move to Space starts with the chosen tab, which may not be the active one.
    pub fn take_tab(&mut self, tab: String, window: &mut Window, cx: &mut Context<Self>) {
        self.take = Some(tab);
        self.go(Step::Name, window, cx);
    }

    pub fn pick_icon(&mut self, cx: &mut Context<Self>) {
        self.picking_icon = true;
        cx.notify();
    }

    fn go(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.back = step < self.step;
        self.step_version += 1;
        self.start_slide(cx);
        self.picking_icon = false;
        self.step = step;
        if step == Step::Name {
            window.focus(&self.name.focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Moves the new step in from its side, from where the last one stands when that's still moving.
    fn start_slide(&mut self, cx: &App) {
        if bay_widgets::motion::reduced(cx) {
            self.slide = Tween::still(0.);
            return;
        }
        let now = bay_widgets::clock::now();
        let from = self.slide.value(now) + if self.back { -1. } else { 1. };
        self.slide = Tween::still(from.clamp(-1., 1.));
        self.slide
            .to(0., motion::PANEL, bay_widgets::motion::QUAD_OUT, now, 0.);
    }

    /// Closes once it has faded out.
    fn close(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        cx.notify();
    }

    fn on_close(&mut self, _: &Close, _: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
    }

    fn on_submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        let on_control =
            !self.focus.is_focused(window) && !self.name.focus_handle(cx).is_focused(window);
        if on_control {
            // Return presses the control it's on.
            cx.propagate();
            return;
        }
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
        bay_runtime::space_panel::name(self.name.read(cx).text()).to_owned()
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let (name, icon, look, take, shared, w) = (
            self.typed_name(cx),
            self.icon.clone(),
            self.look.clone(),
            self.take.clone(),
            self.shared,
            self.window_id.clone(),
        );
        let mut transfer = None;
        self.host.edit(cx, |b| {
            let from = b.windows.get(&w).map(|win| win.space_id.clone());
            let tab = take.filter(|id| {
                b.tabs
                    .get(id)
                    .is_some_and(|t| t.window_id == w && from.as_ref() == Some(&t.space_id))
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
            self.host.move_tab_to_space(&tab, &space, &w, cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(space) = self.space.clone() else {
            return;
        };
        let patch = SpacePatch {
            name: Some(self.typed_name(cx)),
            icon: Some(self.icon.clone()),
            ..self.look_patch()
        };
        let w = self.window_id.clone();
        self.host.edit(cx, |b| {
            b.record_sidebar_edit(Some(&w), |b| b.update_space(&space, patch))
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
            _ => vec![bay_theme::space_color(&self.look.color).swatch.to_owned()],
        }
    }

    /// The look as a change to its space.
    fn look_patch(&self) -> SpacePatch {
        let look = self.look.clone();
        SpacePatch {
            color: Some(look.color),
            theme: Some(look.theme),
            follow_site: look.follow_site,
            ..Default::default()
        }
    }

    fn changed_look(&self, cx: &mut Context<Self>) {
        if self.look_only
            && let Some(space) = &self.space
        {
            let patch = self.look_patch();
            self.host.edit(cx, |b| {
                b.record_sidebar_edit(Some(&self.window_id), |b| b.update_space(space, patch))
            });
        } else {
            self.host.refresh(cx);
        }
        cx.notify();
    }

    /// The look's intensity and grain (the defaults without a theme of its own).
    fn dials(&self) -> (f64, f64) {
        self.look
            .theme
            .as_ref()
            .map_or((DEFAULT_INTENSITY, DEFAULT_GRAIN), |t| {
                (t.intensity.0, t.grain.0)
            })
    }

    /// `colors` with the look's intensity and grain.
    fn with_colors(&self, colors: Vec<String>) -> SpaceTheme {
        let (intensity, grain) = self.dials();
        space_theme(colors, intensity, grain)
    }

    fn set_colors(&mut self, colors: Vec<String>, cx: &mut Context<Self>) {
        self.look.theme = Some(self.with_colors(colors));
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

    fn header(&self, title: &'static str, back: bool, r: &Roles, cx: &mut Context<Self>) -> Div {
        div()
            .mb(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::TIGHT))
            .when(back, |d| {
                d.child(tracked(
                    "space-back",
                    IconButton::new("space-back", "chevron.left", "Back", r).on_click(cx.listener(
                        |this, _, window, cx| {
                            let to = match this.step {
                                Step::SignIns => Step::Look,
                                Step::Look => Step::Name,
                                _ => Step::Start,
                            };
                            this.go(to, window, cx);
                        },
                    )),
                ))
            })
            .child(text(TextRole::PanelTitle, r.text, title).flex_1().min_w_0())
            .child(tracked(
                "space-close",
                IconButton::new("space-close", "xmark", "Close", r)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            ))
    }

    /// The space as it'll be: its icon, and its name or "Untitled". While it's named, a click on the icon offers others.
    fn card(&self, big: bool, width: f32, theme: &Theme, r: &Roles, cx: &mut Context<Self>) -> Div {
        let name = self.name.read(cx).text().trim().to_owned();
        let (ink_of_name, name) = if name.is_empty() {
            (r.text_faint, "Untitled".to_owned())
        } else {
            (r.text, name)
        };
        let title = |role| text(role, ink_of_name, name).min_w_0().truncate();
        if !big {
            return well(r)
                .p(px(space::ITEM))
                .flex_row()
                .items_center()
                .gap(px(space::ITEM))
                .child(space_glyph(
                    Some(&self.icon),
                    "",
                    TextRole::Title.size(),
                    theme,
                ))
                .child(title(TextRole::PanelTitle));
        }
        let round = ICON / 2.;
        let icon = div()
            .id("space-icon")
            .size(px(ICON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(round))
            .bg(ink(r.control))
            .hover(|d| d.bg(ink(r.control_hover)))
            .tooltip(bay_widgets::tooltip("Change Icon"))
            .aria_expanded(self.picking_icon)
            .child(space_glyph(
                Some(&self.icon),
                "",
                TextRole::PageTitle.size(),
                theme,
            ));
        let icon = picture_button(
            icon,
            "Change Icon",
            round,
            r,
            cx.listener(|this, _, _, cx| {
                this.picking_icon = !this.picking_icon;
                cx.notify();
            }),
        );
        let count = self
            .space
            .as_ref()
            .map_or(usize::from(self.take.is_some()), |space| {
                self.host.store(cx).space_tab_ids(space).len()
            });
        let tabs = tab_count(count);
        well(r)
            .p(px(space::ROW))
            .gap(px(space::ITEM))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(tracked("space-icon", icon))
                    .child(text(TextRole::Support, r.text_second, tabs)),
            )
            .child(title(TextRole::Title))
            .when(self.picking_icon, |d| {
                d.child(self.icons(width - 2. * space::ROW, theme, r, cx))
            })
    }

    fn icons(&self, width: f32, theme: &Theme, r: &Roles, cx: &mut Context<Self>) -> Div {
        div()
            .grid()
            .grid_cols((width / ICON_CELL).max(1.) as u16)
            .children(SPACE_EMOJI.iter().map(|&emoji| {
                let chosen = emoji == self.icon;
                let cell = div()
                    .id(SharedString::from(format!("emoji:{emoji}")))
                    .size(px(ICON_CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(corner::CONTROL))
                    .when(chosen, |d| d.bg(ink(r.selected)))
                    .when(!chosen, |d| d.hover(|d| d.bg(ink(r.hovered))))
                    .aria_toggled(chosen.into())
                    .child(space_glyph(Some(emoji), "", TextRole::Title.size(), theme));
                div().flex().justify_center().child(picture_button(
                    cell,
                    emoji,
                    corner::CONTROL,
                    r,
                    cx.listener(move |this, _, window, cx| {
                        emoji.clone_into(&mut this.icon);
                        this.picking_icon = false;
                        window.focus(&this.name.focus_handle(cx), cx);
                        cx.notify();
                    }),
                ))
            }))
    }

    /// The color wheel (ThemeEditor's ColorField): hue round the center, lightness out from it; the first color's dot
    /// drags and the others follow it in the harmony. Under it, how the window looks and what the colors do.
    fn wheel(&self, width: f32, r: &Roles, cx: &mut Context<Self>) -> Div {
        let appearance = self
            .host
            .store(cx)
            .settings
            .str("appearance")
            .unwrap_or("auto")
            .to_owned();
        let count = self.colors().len();
        let size = if width >= WIDE_LOOK {
            IconButtonSize::Regular
        } else {
            IconButtonSize::Small
        };
        // Remove a color, add one, or try the next harmony: each rearranges the colors from the first.
        let arrangements: [(_, _, _, _, Rearrange); 3] = [
            ("theme-minus", "minus", "Remove Color", count > 1, |h, n| {
                harmony_after_removing(h, n - 1)
            }),
            (
                "theme-plus",
                "plus",
                "Add Color",
                count < MAX_THEME_COLORS,
                |_, n| default_harmony(n + 1),
            ),
            (
                "theme-harmony",
                "dice",
                "Change Harmony",
                count > 1,
                next_harmony,
            ),
        ];
        let schemes = [
            ("auto", "sparkles", "Automatic"),
            ("light", "sun.max", "Light"),
            ("dark", "moon", "Dark"),
        ];
        let scheme = schemes
            .iter()
            .find(|(mode, ..)| *mode == appearance)
            .map_or("Automatic", |(_, _, name)| *name);
        let schemes = schemes.map(|(mode, symbol, name)| {
            let id = SharedString::from(format!("scheme:{mode}"));
            let button = IconButton::new(id.clone(), symbol, name, r)
                .size(size)
                .on(appearance == mode)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.host.edit(cx, |b| {
                        b.update_settings([("appearance".to_owned(), serde_json::json!(mode))])
                    });
                    this.host.set_appearance(mode);
                }));
            tracked(id, button)
        });
        let arrangements = arrangements.map(|(id, symbol, name, enabled, next)| {
            let button = IconButton::new(id, symbol, name, r)
                .size(size)
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let colors = this.colors();
                    let h = next(this.harmony, colors.len());
                    this.arrange(colors[0].clone(), h, cx);
                }));
            tracked(id, button)
        });
        let buttons = || div().flex().gap(px(space::HAIR));
        column(space::SMALL).child(self.field(width, r, cx)).child(
            div()
                .flex()
                .justify_between()
                .child(
                    buttons()
                        .id("theme-appearance")
                        .role(Role::Group)
                        .aria_label("Appearance")
                        .aria_description(scheme)
                        .children(schemes),
                )
                .child(buttons().children(arrangements)),
        )
    }

    fn controls(&self, width: f32, r: &Roles, cx: &mut Context<Self>) -> Div {
        let store = self.host.store(cx);
        let styled = !bay_theme::window_style(store, Some(&self.window_id))
            .colors
            .is_empty();
        column(space::BLOCK)
            .when(styled, |d| {
                d.child(text(
                    TextRole::Support,
                    r.text_second,
                    "A mod sets this window’s colors now. The space’s show when the mod is off.",
                ))
            })
            .child(self.wheel(width, r, cx))
            .child(self.swatches(width, r, cx))
            .child(self.look_controls(width, r, cx))
            .child(self.site_color(r, cx))
    }

    /// The first color moved to the wheel's point (`x`, `y`): the others follow in the harmony.
    fn place_first(&mut self, x: f32, y: f32, width: f32, radius: f32, cx: &mut Context<Self>) {
        let (cx0, cy0) = (width / 2., width * 236. / 268. / 2.);
        let (dx, dy) = (x - cx0, y - cy0);
        let distance = ((dx * dx + dy * dy).sqrt() / radius).min(1.);
        let angle = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.);
        let first = wheel_color(angle as f64, distance as f64);
        let h = self.harmony;
        self.arrange(first, h, cx);
    }

    fn swatches(&self, width: f32, r: &Roles, cx: &mut Context<Self>) -> Div {
        // What fits between the arrows, with a hair between two.
        let arrows = 2. * IconButtonSize::Small.side();
        let per_page = (width - arrows + space::HAIR) / (ColorDot::SIZE + space::HAIR);
        let per_page = per_page.max(1.) as usize;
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
                self.host
                    .plugin_themes()
                    .into_iter()
                    .map(|(name, colors)| (name, None, colors)),
            )
            .collect();
        let pages = all.len().div_ceil(per_page);
        let page = self.page.min(pages.saturating_sub(1));
        let shown: Vec<_> = all
            .into_iter()
            .skip(page * per_page)
            .take(per_page)
            .map(|(name, preset, colors)| {
                let chosen = match &preset {
                    Some(c) => self.look.theme.is_none() && self.look.color == *c,
                    None => self.look.theme.as_ref().is_some_and(|t| t.colors == colors),
                };
                let id = SharedString::from(format!("swatch:{name}"));
                let dot = ColorDot::new(id.clone(), name, &colors, chosen, r).on_click(
                    cx.listener(move |this, _, _, cx| {
                        match &preset {
                            Some(c) => {
                                this.look.color.clone_from(c);
                                this.look.theme = None;
                            }
                            None => this.look.theme = Some(this.with_colors(colors.clone())),
                        }
                        this.harmony = default_harmony(this.colors().len());
                        this.changed_look(cx);
                    }),
                );
                tracked(id, dot)
            })
            .collect();
        let arrow = |id: &'static str, symbol: &'static str, name: &'static str| {
            IconButton::new(id, symbol, name, r).size(IconButtonSize::Small)
        };
        div()
            .flex()
            .items_center()
            .child(tracked(
                "swatch-prev",
                arrow("swatch-prev", "chevron.left", "Previous Colors")
                    .disabled(page == 0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page = page.saturating_sub(1);
                        cx.notify();
                    })),
            ))
            .child(
                div()
                    .id("theme-swatches")
                    .role(Role::RadioGroup)
                    .aria_label("Color")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .gap(px(space::HAIR))
                    .children(shown),
            )
            .child(tracked(
                "swatch-next",
                arrow("swatch-next", "chevron.right", "Next Colors")
                    .disabled(page + 1 >= pages)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page = page + 1;
                        cx.notify();
                    })),
            ))
    }

    /// "Take the site's color" (ThemeEditor's SiteColorRow): a page with a color of its own tints the window. On by
    /// default for a preset color, off for a theme of its own.
    fn site_color(&self, r: &Roles, cx: &mut Context<Self>) -> Div {
        let on = self
            .look
            .follow_site
            .unwrap_or_else(|| self.look.theme.as_ref().is_none_or(|t| t.colors.is_empty()));
        let title = "Take the site’s color";
        let switch = Switch::new("theme-site-color", title, on, r).on_click(cx.listener(
            move |this, _, _, cx| {
                this.look.follow_site = Some(!on);
                this.changed_look(cx);
            },
        ));
        let row = Row::new(title, r)
            .detail("Tints the window")
            .control(switch);
        group(r, [row.into_any_element()])
    }

    // MARK: Steps

    /// A new space's start: with nothing in it, or with the shown tab.
    fn start_step(&self, r: &Roles, cx: &mut Context<Self>) -> AnyElement {
        let tab = {
            let b = self.host.store(cx);
            b.active_tab_id(&self.window_id, None)
                .and_then(|id| b.tabs.get(&id))
                .filter(|t| !t.url.is_empty() && !t.pinned && !t.pinned_page())
                .map(|t| (t.id.clone(), bay_runtime::library::lists::tab_title(t)))
        };
        let choice = |id: &'static str,
                      symbol: &'static str,
                      title: &'static str,
                      detail: String,
                      take: Option<String>| {
            let detail = div().line_clamp(2).child(SharedString::from(detail));
            let row = Row::new(title, r)
                .icon(icon_tile(r, symbol))
                .detail(detail)
                .opens()
                .on_click(
                    id,
                    cx.listener(move |this, _, window, cx| {
                        this.take = take.clone();
                        this.go(Step::Name, window, cx);
                    }),
                );
            tracked(id, row).into_any_element()
        };
        let empty = choice(
            "space-empty",
            "plus",
            "Empty space",
            "With no tabs".to_owned(),
            None,
        );
        let take = tab.map(|(id, title)| {
            choice(
                "space-take",
                "arrow.up.right",
                "Take this tab",
                title,
                Some(id),
            )
        });
        group(r, [empty].into_iter().chain(take)).into_any_element()
    }

    fn name_step(
        &self,
        width: f32,
        editing: bool,
        theme: &Theme,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, kind) = if editing {
            ("Change Look", ButtonKind::Normal)
        } else {
            ("Continue", ButtonKind::Main)
        };
        let next = wide_button("space-continue", title, kind, r)
            .on_click(cx.listener(|this, _, window, cx| this.go(Step::Look, window, cx)));
        steps()
            .child(self.card(true, width, theme, r, cx))
            .child(Field::new(&self.name, r))
            .child(tracked("space-continue", next))
            .when(editing, |d| d.child(self.done(r, cx)))
            .into_any_element()
    }

    fn look_step(
        &self,
        width: f32,
        editing: bool,
        theme: &Theme,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = if editing {
            self.done(r, cx)
        } else {
            let next = wide_button("space-continue", "Continue", ButtonKind::Main, r)
                .on_click(cx.listener(|this, _, window, cx| this.go(Step::SignIns, window, cx)));
            tracked("space-continue", next)
        };
        steps()
            .child(self.card(false, width, theme, r, cx))
            .child(self.controls(width, r, cx))
            .child(button)
            .into_any_element()
    }

    fn done(&self, r: &Roles, cx: &mut Context<Self>) -> Stateful<Div> {
        let done = wide_button("space-done", "Done", ButtonKind::Main, r)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        tracked("space-done", done)
    }

    fn sign_ins_step(
        &self,
        width: f32,
        theme: &Theme,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let from = {
            let b = self.host.store(cx);
            b.windows
                .get(&self.window_id)
                .and_then(|w| b.spaces.get(&w.space_id))
                .map_or("your other spaces".to_owned(), |s| s.name.clone())
        };
        let option = |id: &'static str, title: &'static str, detail: String, shared: bool| {
            let row = Row::new(title, r)
                .detail(SharedString::from(detail))
                .choice(self.shared == shared)
                .on_click(
                    id,
                    cx.listener(move |this, _, _, cx| {
                        this.shared = shared;
                        cx.notify();
                    }),
                );
            tracked(id, row).into_any_element()
        };
        let options = [
            option(
                "signins-shared",
                "Shared sign-ins",
                format!("Same passwords and Favorites as {from}"),
                true,
            ),
            option(
                "signins-own",
                "Its own sign-ins",
                "Its own passwords, history and Favorites".to_owned(),
                false,
            ),
        ];
        let create = wide_button("space-create", "Create Space", ButtonKind::Main, r)
            .on_click(cx.listener(|this, _, _, cx| this.create(cx)));
        steps()
            .child(self.card(false, width, theme, r, cx))
            .child(
                div()
                    .id("signins")
                    .role(Role::RadioGroup)
                    .aria_label("Sign-ins")
                    .child(group(r, options)),
            )
            .child(tracked("space-create", create))
            .into_any_element()
    }
}

/// The icon's circle on a new space's card, and an icon to pick.
const ICON: f32 = 44.;
const ICON_CELL: f32 = 30.;

/// Notes where `control` is drawn, under its own name, for the tests.
fn tracked(id: impl Into<SharedString>, control: impl IntoElement) -> Stateful<Div> {
    let id = id.into();
    let place = div()
        .id(SharedString::from(format!("{id}-place")))
        .flex_none()
        .flex()
        .flex_col();
    motion_probe::track(id, place).child(control)
}

fn wide_button(id: &'static str, title: &'static str, kind: ButtonKind, r: &Roles) -> Button {
    Button::new(id, title, r).kind(kind)
}

fn steps() -> Div {
    column(space::ROW)
}

/// A column with `gap` between what's in it.
fn column(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap))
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
            let b = self.host.store(cx);
            let dark = matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            );
            let look = bay_theme::LookInputs {
                contrast: bay_platform::a11y::increase_contrast(),
                app_dark: dark,
                preview: self.preview(),
            };
            let theme = bay_theme::theme_for_rc(&bay_theme::theme_key(
                b,
                Some(&self.window_id),
                None,
                &look,
            ));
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
        // Solid whatever Glass is set to: colors are judged on it.
        let look = solid_look(SurfaceRole::Popover, &theme);
        let r = &look.roles;
        let open = !self.closing;
        let Some(shown) = surface_presence("space-panel-shown", look.role, open, window, cx) else {
            cx.defer_in(window, |this, _, cx| {
                this.host.close_panel(&this.window_id, cx)
            });
            return div().into_any_element();
        };
        motion_probe::sample("space-panel", shown);
        style_field(&self.name, r, cx);
        let width = if self.look_only {
            LOOK_WIDTH
        } else {
            sidebar_width - 2. * space::LABEL
        };
        let pad = if self.look_only {
            space::BLOCK
        } else {
            space::ROW
        };
        let inner = width - pad * 2.;
        let editing = self.space.is_some();
        let title = match self.step {
            Step::Look => "Look",
            Step::SignIns => "Sign-ins",
            _ if editing => "Edit space",
            _ => "New space",
        };
        let back = !matches!(self.step, Step::Start) && !(editing && self.step == Step::Name);
        let body = if self.look_only {
            div()
                .child(self.header(title, false, r, cx))
                .child(self.controls(inner, r, cx))
                .into_any_element()
        } else {
            let step = match self.step {
                Step::Start => self.start_step(r, cx),
                Step::Name => self.name_step(inner, editing, &theme, r, cx),
                Step::Look => self.look_step(inner, editing, &theme, r, cx),
                Step::SignIns => self.sign_ins_step(inner, &theme, r, cx),
            };
            let now = bay_widgets::clock::now();
            if !self.slide.done(now) {
                window.request_animation_frame();
            }
            let slide = self.slide.value(now) as f32;
            let here = 1. - slide.abs();
            motion_probe::sample("space-step", here);
            div()
                .child(self.header(title, back, r, cx))
                .child(
                    div()
                        .relative()
                        .left(px(slide * STEP_SLIDE))
                        .opacity(here)
                        .child(step),
                )
                .into_any_element()
        };
        let sidebar_open = self
            .host
            .store(cx)
            .windows
            .get(&self.window_id)
            .is_none_or(|w| w.sidebar_open);
        let inset = if self.look_only {
            if sidebar_open {
                sidebar_width + space::ITEM
            } else {
                space::ITEM
            }
        } else {
            space::LABEL
        };
        let left = if right {
            f32::from(window.viewport_size().width) - inset - width
        } else {
            inset
        };
        let bounds = self.bounds.clone();
        // It comes up from the foot of the sidebar.
        let foot = if self.look_only { space::ROW } else { FOOT };
        let tallest = f32::from(window.viewport_size().height) - foot - space::ROW;
        let panel = div()
            .id("space-panel")
            .absolute()
            .bottom(px(foot - space::ITEM * (1. - shown)))
            .left(px(left))
            .w(px(width))
            .role(Role::Dialog)
            .aria_label(title)
            .key_context("SpacePanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::on_submit))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if event.keystroke.key == "tab"
                    && !(modifiers.platform || modifiers.control || modifiers.alt)
                {
                    // Tab stays in the panel.
                    window.focus_next_in(&this.focus, modifiers.shift, cx);
                    cx.stop_propagation();
                }
            }))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                gpui::canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                Surface::new("space-panel-surface", &look)
                    .shown(shown)
                    .child(
                        div()
                            .id("space-panel-body")
                            .max_h(px(tallest))
                            .overflow_y_scroll()
                            .p(px(pad))
                            .child(body),
                    ),
            );
        deferred(
            div()
                .absolute()
                .inset_0()
                .when(!open, |d| d.pointer_events_none())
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
        .into_any_element()
    }
}
