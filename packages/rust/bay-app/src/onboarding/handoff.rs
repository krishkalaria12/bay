//! "Where are you coming from?" as a handoff (onboarding/importStep.tsx): the card in two, the browser you're leaving
//! on the left in its own colours, Bay on the right. Drag the old browser's icon onto Bay's side (or press Return) and
//! the import runs right here on the import window's flow, then the summary welcomes you in.

use std::time::Duration;
use std::{cell::Cell, rc::Rc};

use bay_runtime::import_flow::{
    self as logic, Leaving, Phase, Status, Step as FlowStep, cargo_of, chips_hint, handoff_colors,
    kind_symbol, listed, short_name,
};
use bay_runtime::onboarding::Step;
use bay_widgets::{Icon, color};
use gpui::{AnimationExt, AppContext};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, Pixels, Point,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, img, linear_color_stop,
    linear_gradient, point, prelude::FluentBuilder, px,
};
use serde_json::Value;

use super::OnboardingView;
use super::ui::{Colors, progress};
use crate::app::Shell;
use crate::import::flow::ImportFlow;

type Cx<'a> = Context<'a, OnboardingView>;

const ICON: f32 = 84.;
const BAY_SKY: &str = "#2A2C4B";
const BAY_GLOW: &str = "#E8714A";
const TOOTH: f32 = 8.;
const DIP: f32 = 26.;
const DOTS: usize = 15;
/// Bay's icon has a night sky; its half shares a few of the stars: x, y (fractions) and radius.
const STARS: [(f32, f32, f32); 11] = [
    (0.12, 0.1, 2.),
    (0.34, 0.06, 1.5),
    (0.58, 0.13, 2.),
    (0.82, 0.08, 1.5),
    (0.9, 0.22, 2.),
    (0.2, 0.3, 1.5),
    (0.72, 0.34, 1.5),
    (0.08, 0.62, 2.),
    (0.88, 0.58, 1.5),
    (0.3, 0.84, 1.5),
    (0.64, 0.9, 2.),
];

/// The handoff's own state (ImportStep's).
pub struct Handoff {
    pub flow: Entity<ImportFlow>,
    /// The browsers installed, found straight away.
    found: Vec<Leaving>,
    chosen: Option<String>,
    /// Dropped before the scan was done: the browser that waits for it.
    queued: Option<String>,
    notice: Option<String>,
    handed_off: bool,
    /// The icon held: where the press was and where the pointer is.
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    near: bool,
    /// Let go over Bay (or Return): the icon goes in, from where it was, over this long.
    dropping: Option<(f32, f32, u64)>,
    /// The import carries on behind the later steps (Keep Setting Up).
    pub background: bool,
    motion: logic::motion::HandoffMotion,
    half: f64,
    drop_version: usize,
    last_phase: Option<Phase>,
    phase_at: f64,
    icon_bounds: Rc<Cell<gpui::Bounds<Pixels>>>,
    trace: Option<(f64, Vec<Value>)>,
}

impl Handoff {
    pub fn new(shell: Entity<Shell>, cx: &mut Cx) -> Self {
        let flow = cx.new(|cx| {
            let mut flow = ImportFlow::new(shell, None, cx);
            flow.ask_primary_password = false;
            flow
        });
        cx.observe(&flow, |_, _, cx| cx.notify()).detach();
        #[cfg(target_os = "macos")]
        let found = crate::import::places()
            .map(|p| p.installed())
            .unwrap_or_default()
            .into_iter()
            .map(|v| Leaving {
                id: v["id"].as_str().unwrap_or("").to_owned(),
                name: v["name"].as_str().unwrap_or("").to_owned(),
            })
            .collect();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let found = Vec::new();
        Self {
            flow,
            found,
            chosen: None,
            queued: None,
            notice: None,
            handed_off: false,
            drag: None,
            near: false,
            dropping: None,
            background: false,
            motion: logic::motion::HandoffMotion::default(),
            half: 440.,
            drop_version: 0,
            last_phase: None,
            phase_at: 0.,
            icon_bounds: Rc::new(Cell::new(gpui::Bounds::default())),
            trace: None,
        }
    }

    fn scanned(&self, cx: &gpui::App) -> bool {
        self.flow.read(cx).step != FlowStep::Loading
    }

    fn offered(&self, cx: &gpui::App) -> Vec<Leaving> {
        logic::leaving_list(&self.found, &self.flow.read(cx).browsers, self.scanned(cx))
    }

    fn leaving(&self, cx: &gpui::App) -> Option<Leaving> {
        let offered = self.offered(cx);
        offered
            .iter()
            .find(|b| Some(&b.id) == self.chosen.as_ref())
            .or(offered.first())
            .cloned()
    }

    /// The importer's source for the browser shown, once the scan has it.
    fn detail(&self, cx: &gpui::App) -> bool {
        let flow = self.flow.read(cx);
        self.scanned(cx)
            && self
                .leaving(cx)
                .is_some_and(|l| flow.source.as_ref().is_some_and(|s| s.id == l.id))
    }

    pub fn phase(&self, cx: &gpui::App) -> Phase {
        let flow = self.flow.read(cx);
        logic::phase_of(
            flow.step,
            self.handed_off,
            self.queued.is_some(),
            flow.unlocking,
            self.leaving(cx).is_some(),
        )
    }

    /// Whether the icon may go in now.
    fn ready(&self, cx: &gpui::App) -> bool {
        if self.phase(cx) != Phase::Handoff {
            return false;
        }
        if !self.detail(cx) {
            return true;
        }
        let flow = self.flow.read(cx);
        flow.source
            .as_ref()
            .is_some_and(|s| logic::can_drop(s, &flow.kinds, &flow.source_profiles, &flow.spaces))
    }

    fn name(&self, cx: &gpui::App) -> String {
        self.leaving(cx)
            .map_or_else(String::new, |l| short_name(&l.name).to_owned())
    }

    /// The flow follows the browser shown, and a queued drop goes once its scan is done.
    fn follow(&mut self, cx: &mut Cx) {
        if !self.scanned(cx) {
            return;
        }
        let leaving = self.leaving(cx);
        let flow = self.flow.read(cx);
        if let Some(l) = &leaving
            && flow
                .browsers
                .iter()
                .any(|b| b.id == l.id && !b.is_dia_tabs())
            && flow.source.as_ref().is_none_or(|s| s.id != l.id)
        {
            let id = l.id.clone();
            self.flow.update(cx, |f, cx| f.choose(&id, cx));
        }
        if let Some(queued) = self.queued.clone() {
            if self.detail(cx) && leaving.as_ref().is_some_and(|l| l.id == queued) {
                self.queued = None;
                self.begin(cx);
            } else if !self.flow.read(cx).browsers.iter().any(|b| b.id == queued) {
                let name = self
                    .found
                    .iter()
                    .find(|b| b.id == queued)
                    .map_or("That browser", |b| short_name(&b.name));
                self.notice = Some(format!("{name} has nothing to bring over yet."));
                self.queued = None;
            }
        }
    }

    fn begin(&mut self, cx: &mut Cx) {
        let Some(source) = self.flow.read(cx).source.clone() else {
            return;
        };
        if logic::needs_window(&source) {
            crate::import::open(Some(source.id.clone()), cx);
            self.handed_off = true;
            return cx.notify();
        }
        self.flow.update(cx, |f, cx| f.import_now(cx));
    }

    /// The icon goes into Bay's: from wherever the drag let go of it, or along the dotted path for Return.
    fn drop(&mut self, from_drag: bool, cx: &mut Cx) {
        if self.dropping.is_some() || !self.ready(cx) {
            return;
        }
        let Some(leaving) = self.leaving(cx) else {
            return;
        };
        self.notice = None;
        let (dx, dy) = self.drag.map_or((0., 0.), |(a, b)| {
            (f32::from(b.x - a.x), f32::from(b.y - a.y))
        });
        let travel = if from_drag { 220 } else { 520 };
        self.drop_version += 1;
        let version = self.drop_version;
        let delay = self.motion.drop(
            self.half,
            from_drag,
            crate::motion::now(),
            cx.reduce_motion(),
        );
        self.dropping = Some((dx, dy, travel));
        self.drag = None;
        cx.notify();
        let detail = self.detail(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |view, cx| {
                let h = &mut view.handoff;
                if h.drop_version != version || h.dropping.is_none() {
                    return;
                }
                h.dropping = None;
                h.near = false;
                // The drop always moves on (importStep's begin or setQueued): fold now, so a refusal that comes back
                // before the next frame still returns the icon to its side.
                h.motion
                    .open(false, crate::motion::now(), cx.reduce_motion());
                if detail {
                    h.begin(cx);
                } else {
                    h.queued = Some(leaving.id.clone());
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn dev(&mut self, command: &Value, cx: &mut Cx) {
        if std::env::var_os("BAY_BACKGROUND").is_some() {
            if let Some(on) = command["motionTrace"].as_bool() {
                self.trace = on.then(|| (crate::motion::now(), Vec::new()));
            }
            if let Some(found) = command["found"].as_array() {
                self.found = found
                    .iter()
                    .filter_map(|b| {
                        Some(Leaving {
                            id: b["id"].as_str()?.to_owned(),
                            name: b["name"].as_str()?.to_owned(),
                        })
                    })
                    .collect();
            }
            if let Some(flow) = command.get("flow") {
                self.flow.update(cx, |f, cx| {
                    let _ = f.dev(flow, cx);
                });
            }
        }
        let arg = |k: &str| command.get(k).and_then(Value::as_str).map(str::to_owned);
        if let Some(id) = arg("choose") {
            self.chosen = Some(id);
            self.notice = None;
        }
        if let Some(chip) = arg("chip") {
            let arc = self.flow.read(cx).is_arc();
            self.flow.update(cx, |f, cx| {
                if arc {
                    f.toggle_space(&chip, cx)
                } else {
                    f.toggle_profile(&chip, cx)
                }
            });
        }
        if command.get("drop").is_some() {
            self.drop(false, cx);
        }
        if command.get("skipPasswords").is_some() {
            self.flow.update(cx, |f, cx| f.skip_encrypted(cx));
        }
        cx.notify();
    }

    pub fn describe_motion(&self) -> Value {
        let b = self.icon_bounds.get();
        serde_json::json!({"frame":self.motion.frame(crate::motion::now()),"dropping":self.dropping.is_some(),
            "iconBounds":[f32::from(b.origin.x),f32::from(b.origin.y),f32::from(b.size.width),f32::from(b.size.height)],
            "trace":self.trace.as_ref().map(|(_,frames)|frames)})
    }
}

/// Return, or the half's main button.
pub fn primary(view: &mut OnboardingView, cx: &mut Cx) {
    match view.handoff.phase(cx) {
        Phase::Handoff => view.handoff.drop(false, cx),
        Phase::Welcome => finish(view, cx),
        Phase::Window => {
            let name = view.handoff.name(cx);
            view.advance(Some(vec![format!("Your things from {name}")]), cx);
        }
        Phase::Empty => view.advance(Some(Vec::new()), cx),
        _ => {}
    }
}

pub fn keep_setting_up(view: &mut OnboardingView, cx: &mut Cx) {
    view.handoff.background = true;
    view.advance(None, cx);
}

fn finish(view: &mut OnboardingView, cx: &mut Cx) {
    let name = view.handoff.name(cx);
    let brought = !view.handoff.flow.read(cx).counts.summary().is_empty();
    view.advance(
        Some(if brought {
            vec![format!("Your things from {name}")]
        } else {
            Vec::new()
        }),
        cx,
    );
}

/// Below the card while the import runs behind the other steps, then what it brought (BackgroundImportStatus).
pub fn background_status(view: &OnboardingView, cx: &mut Cx) -> Option<AnyElement> {
    if !view.handoff.background || view.state.step == Step::Import {
        return None;
    }
    let flow = view.handoff.flow.read(cx);
    let name = flow.source.as_ref().map_or_else(
        || "your browser".to_owned(),
        |s| short_name(&s.name).to_owned(),
    );
    let moving = flow.step == FlowStep::Progress;
    let summary = flow.counts.summary();
    let failed = !flow.failures.is_empty();
    let text = if moving {
        format!("Moving in from {name}…")
    } else if failed {
        format!("Some of your things from {name} didn't make it.")
    } else if !summary.is_empty() {
        format!("{} came along.", listed(&summary))
    } else {
        format!("Moved in from {name}.")
    };
    let white = color("#FFFFFF");
    Some(
        div()
            .h(px(28.))
            .px(px(12.))
            .rounded(px(14.))
            .flex()
            .items_center()
            .gap(px(7.))
            .bg(color("rgba(20,20,24,0.72)"))
            .child(if moving {
                light_spinner(14.)
            } else {
                Icon::new(if failed {
                    "exclamationmark.triangle.fill"
                } else {
                    "checkmark"
                })
                .size(11.)
                .color(white)
                .into_any_element()
            })
            .child(
                div()
                    .max_w(px(560.))
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(white)
                    .child(SharedString::from(text)),
            )
            .into_any_element(),
    )
}

fn light_spinner(size: f32) -> AnyElement {
    let theme = bay_theme::Theme {
        text_secondary: "#FFFFFF".into(),
        ..bay_theme::theme_for("plum:dark")
    };
    crate::import::spinner(&theme, size).into_any_element()
}

fn text(s: impl Into<String>) -> SharedString {
    SharedString::from(s.into())
}

fn headline(title: &str, subtitle: Option<&str>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .text_size(px(30.))
                .line_height(px(34.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(color("#FFFFFF"))
                .children(
                    title
                        .split('\n')
                        .map(|line| div().child(super::tracked::label(line, -0.8))),
                ),
        )
        .when_some(subtitle, |d, s| {
            d.child(
                div()
                    .max_w(px(340.))
                    .text_center()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(color("rgba(255,255,255,0.72)"))
                    .child(text(s)),
            )
        })
}

fn pill(id: impl Into<gpui::ElementId>, title: &str, filled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(34.))
        .rounded(px(17.))
        .px(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .when(filled, |d| {
            d.bg(color("rgba(255,255,255,0.92)"))
                .hover(|d| d.bg(color("#FFFFFF")))
        })
        .when(!filled, |d| {
            d.border(px(1.))
                .border_color(color("rgba(255,255,255,0.28)"))
                .hover(|d| d.bg(color("rgba(255,255,255,0.12)")))
        })
        .role(gpui::Role::Button)
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(if filled {
                    BAY_SKY
                } else {
                    "rgba(255,255,255,0.85)"
                }))
                .child(text(title)),
        )
}

fn actions(children: Vec<AnyElement>) -> AnyElement {
    div()
        .mt(px(20.))
        .flex()
        .gap(px(8.))
        .children(children)
        .into_any_element()
}

/// A soft light behind an icon.
fn glow(tint: &str, opacity: f32, top: f32) -> AnyElement {
    let c = color(tint);
    div()
        .absolute()
        .top(px(top + 12.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .size(px(ICON - 24.))
                .rounded(px((ICON - 24.) / 2.))
                .bg(c)
                .opacity(opacity)
                .shadow(vec![gpui::BoxShadow {
                    color: c.into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(70.),
                    spread_radius: px(10.),
                    inset: false,
                }]),
        )
        .into_any_element()
}

fn app_icon(id: &str, size: f32) -> AnyElement {
    match crate::import::browser_icon(id) {
        Some(image) => img(image).size(px(size)).into_any_element(),
        None => div()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new("globe").size(size * 0.6).color(color("#FFFFFF")))
            .into_any_element(),
    }
}

pub fn render(
    view: &mut OnboardingView,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut Cx,
) -> AnyElement {
    view.handoff.follow(cx);
    let now = crate::motion::now();
    let phase = view.handoff.phase(cx);
    view.handoff.half = f64::from(width / 2.);
    view.handoff
        .motion
        .open(phase == Phase::Handoff, now, cx.reduce_motion());
    if view.handoff.last_phase != Some(phase) {
        view.handoff.last_phase = Some(phase);
        view.handoff.phase_at = now;
    }
    if view.handoff.motion.moving(now)
        || (!cx.reduce_motion() && matches!(phase, Phase::Handoff | Phase::Moving))
    {
        window.request_animation_frame();
    }
    if let Some((start, frames)) = &mut view.handoff.trace
        && frames.len() < 256
    {
        frames.push(serde_json::json!({"at":now - *start,"frame":view.handoff.motion.frame(now)}));
    }
    let h = &view.handoff;
    let frame = h.motion.frame(now);
    let split = frame.split as f32;
    let lift = frame.lift as f32;
    let near = frame.near as f32;
    let half = width / 2.;
    let icon_top = (height * 0.24).round();
    let leaving = h.leaving(cx);
    let offered = h.offered(cx);
    let name = h.name(cx);
    let ready = h.ready(cx);
    let detail = h.detail(cx);
    let open = phase == Phase::Handoff;
    let breathe = if phase == Phase::Moving && !cx.reduce_motion() {
        (1. - ((now - h.phase_at) * std::f64::consts::PI / 0.9).cos()) / 2.
    } else {
        0.
    };
    let bay_scale = 1. + near * 0.1 + frame.gulp as f32 * 0.14 + breathe as f32 * 0.04;
    let colors = Colors::of(true);

    let mut root = div()
        .id("handoff")
        .relative()
        .size_full()
        .flex()
        .overflow_hidden()
        // GPUI clips to rectangles, so the card's radius 20 is drawn by the fills themselves.
        .rounded(px(20.))
        .bg(color(BAY_SKY))
        .on_mouse_move(
            cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                let h = &mut this.handoff;
                if let Some((start, _)) = h.drag {
                    h.drag = Some((start, event.position));
                    let dx = f32::from(event.position.x - start.x);
                    let over = ready && half / 2. + dx > half;
                    h.motion.drag(
                        f64::from(dx),
                        f64::from(f32::from(event.position.y - start.y)),
                        over,
                        crate::motion::now(),
                        cx.reduce_motion(),
                    );
                    h.near = over;
                    cx.notify();
                }
            }),
        )
        .on_mouse_up(
            gpui::MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                let h = &mut this.handoff;
                if h.drag.is_none() {
                    return;
                }
                if h.near {
                    h.drop(true, cx);
                } else {
                    let nudge = h.drag.is_some_and(|(a, b)| {
                        f32::from((b.x - a.x).abs()) + f32::from((b.y - a.y).abs()) <= 3.
                    });
                    h.motion
                        .settle(nudge, crate::motion::now(), cx.reduce_motion());
                    h.drag = None;
                    h.near = false;
                    cx.notify();
                }
            }),
        );

    // The browser you're leaving.
    if split < 1.
        && let Some(l) = &leaving
    {
        let [top_right, bottom_left] = handoff_colors(&l.id);
        let flow = h.flow.read(cx);
        let picked = (
            flow.source.clone(),
            flow.spaces.clone(),
            flow.source_profiles.clone(),
        );
        let hint = if detail {
            chips_hint(picked.0.as_ref())
        } else {
            chips_hint(None)
        };
        let title = format!("A farewell\nto {}", short_name(&l.name));
        let chips: Vec<AnyElement> = if detail {
            chips(&picked, cx)
        } else {
            Vec::new()
        };
        let switcher = (offered.len() > 1).then(|| switcher(&offered, &l.id, cx));
        root = root.child(
            div()
                .relative()
                .w(px(half * (1. - split)))
                .h_full()
                .flex_none()
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .w(px(half))
                        .h_full()
                        .rounded_l(px(20.))
                        .bg(linear_gradient(
                            215.,
                            linear_color_stop(color(top_right), 0.),
                            linear_color_stop(color(bottom_left), 1.),
                        ))
                        .children(bay_widgets::grain(0.07, 1., window))
                        .child(glow("#FFFFFF", 0.35, icon_top))
                        .child(
                            div()
                                .absolute()
                                .top(px(icon_top + ICON + 26.))
                                .left(px(28.))
                                .right(px(28.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .child(
                                            div()
                                                .relative()
                                                .top(px(-6. * lift))
                                                .opacity(1. - lift)
                                                .child(headline(&title, Some(hint))),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .top(px(6. * (1. - lift)))
                                                .opacity(lift)
                                                .child(headline(
                                                    "Thanks for\nthe memories",
                                                    Some("Bay will take it from here."),
                                                )),
                                        ),
                                )
                                .when(!chips.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .mt(px(18.))
                                            .flex()
                                            .flex_wrap()
                                            .justify_center()
                                            .gap(px(6.))
                                            .children(chips),
                                    )
                                }),
                        )
                        .children(switcher),
                ),
        );
    }

    // Bay's half.
    let content = bay_content(view, phase, &name, ready, cx);
    let start_fresh = matches!(phase, Phase::Handoff | Phase::Empty);
    root = root.child(
        div()
            .relative()
            .flex_1()
            .h_full()
            .children(STARS.map(|(x, y, r)| {
                div()
                    .absolute()
                    .left(gpui::relative(x))
                    .top(gpui::relative(y))
                    .size(px(r * 2.))
                    .rounded(px(r))
                    .bg(color("#FFFFFF"))
                    .opacity(0.35)
            }))
            .child(glow(BAY_GLOW, 0.55, icon_top))
            .child(
                div()
                    .absolute()
                    .top(px(icon_top))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div().child(
                            div()
                                .relative()
                                .size(px(ICON))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(near > 0., |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .top(px(-12.))
                                            .left(px(-12.))
                                            .size(px(ICON + 24.))
                                            .rounded(px(30.))
                                            .border(px(1.5))
                                            .border_dashed()
                                            .border_color(color("rgba(255,255,255,0.7)"))
                                            .opacity(near)
                                            .scale(0.9 + 0.1 * near),
                                    )
                                })
                                .child(
                                    img(crate::import::app_icon())
                                        .size(px(ICON))
                                        .scale(bay_scale),
                                ),
                        ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(icon_top + ICON + 26.))
                    .left(px(32.))
                    .right(px(32.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(content)
                    .with_animation(
                        gpui::ElementId::Name(
                            format!(
                                "bay-{phase:?}-{}-{}",
                                h.queued.is_some(),
                                h.flow.read(cx).unlocking
                            )
                            .into(),
                        ),
                        gpui::Animation::new(Duration::from_millis(if open { 420 } else { 680 }))
                            .with_easing(move |t| {
                                let p = if open {
                                    t
                                } else {
                                    ((t * 680. - 260.) / 420.).clamp(0., 1.)
                                };
                                1. - (1. - p).powi(3)
                            }),
                        |d, t| d.opacity(t).mt(px((1. - t) * 8.)),
                    ),
            )
            .when(start_fresh, |d| {
                d.child(
                    div().absolute().right(px(22.)).bottom(px(22.)).child(
                        pill("start-fresh", "Start fresh", false)
                            .on_click(cx.listener(|this, _, _, cx| this.advance(None, cx))),
                    ),
                )
            }),
    );

    if split < 1. {
        // The tear: diamonds of Bay's sky biting into the other side.
        root = root.child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let step = TOOTH * std::f32::consts::SQRT_2;
                    let radius = step / 2.;
                    let x = bounds.origin.x + px(half * (1. - split));
                    let mut y = 0.;
                    while y < height + step {
                        let mut path = gpui::PathBuilder::fill();
                        let top = bounds.origin.y + px(y - radius);
                        path.move_to(point(x, top));
                        path.line_to(point(x - px(radius), top + px(radius)));
                        path.line_to(point(x, top + px(step)));
                        path.line_to(point(x + px(radius), top + px(radius)));
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color(BAY_SKY));
                        }
                        y += step;
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .opacity(if split < 0.92 {
                1.
            } else {
                (1. - split) / 0.08
            }),
        );
        // The way across: dots dipping from one icon to the other, a brighter run travelling toward Bay.
        let (from, to) = (half / 2. + ICON / 2. + 16., half * 1.5 - ICON / 2. - 16.);
        let y = icon_top + ICON / 2.;
        root = root.children((0..DOTS).map(|i| {
            let t = i as f32 / (DOTS - 1) as f32;
            div()
                .absolute()
                .left(px(from + (to - from) * t - 1.5))
                .top(px(y + (t * std::f32::consts::PI).sin() * DIP - 1.5))
                .size(px(3.))
                .rounded(px(1.5))
                .bg(color("#FFFFFF"))
                .opacity({
                    let march = if cx.reduce_motion() {
                        0.
                    } else {
                        ((now - h.phase_at) / 1.8).fract() as f32
                    };
                    let behind = (march - t + 1.).rem_euclid(1.);
                    let path = (1. - split / 0.12).clamp(0., 1.)
                        * (1. - frame.absorb as f32)
                        * (1. - lift * 0.5);
                    path * (0.3 + 0.6 * (1.0_f32 - behind * 4.).max(0.))
                })
        }));
    }

    // The icon to drag.
    if let Some(l) = leaving.filter(|_| split < 0.3) {
        let left = half / 2. - ICON / 2.;
        let bounds = h.icon_bounds.clone();
        let icon = div()
            .id("handoff-icon")
            .absolute()
            .size(px(ICON))
            .flex()
            .items_center()
            .justify_center()
            .cursor_grab()
            .tooltip(bay_widgets::tooltip(format!("Drag {name} into Bay")))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(format!(
                "Bring your things from {} to Bay",
                l.name
            )))
            .child(
                div()
                    .id("handoff-source-icon")
                    .child(app_icon(&l.id, ICON))
                    .hover(|d| d.scale(1.04)),
            )
            .child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .scale((1. + lift * 0.08) * (1. - frame.absorb as f32 * 0.65) * (1. - near * 0.08))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    let h = &mut this.handoff;
                    if h.dropping.is_none() {
                        h.drag = Some((event.position, event.position));
                        h.motion.grab(crate::motion::now(), cx.reduce_motion());
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            );
        root = root.child(
            icon.left(px(left + frame.x as f32 - split * half))
                .top(px(icon_top + frame.y as f32))
                .opacity((1. - frame.absorb as f32) * (1. - split / 0.3).clamp(0., 1.)),
        );
    }
    root.child(div().absolute().top(px(26.)).left(px(30.)).child(progress(
        &colors,
        Step::Import,
        true,
    )))
    .into_any_element()
}

/// Arc's spaces, or another browser's profiles, to leave behind or bring along (chipsOf).
fn chips(
    (source, spaces, profiles): &(Option<logic::BrowserSource>, Vec<String>, Vec<String>),
    cx: &mut Cx,
) -> Vec<AnyElement> {
    let Some(source) = source else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if source.is_arc() && source.all_spaces().len() > 1 {
        for (s, _) in source.all_spaces() {
            let name = if s.name.is_empty() {
                "Space".to_owned()
            } else {
                s.name.clone()
            };
            let title = s
                .emoji
                .as_ref()
                .map_or(name.clone(), |e| format!("{e} {name}"));
            let dot = s.emoji.is_none().then(|| s.color.clone()).flatten();
            let on = spaces.contains(&s.id);
            let id = s.id.clone();
            out.push(chip(
                &format!("chip-{}", s.id),
                &title,
                dot.as_deref(),
                on,
                cx,
                move |f, cx| f.toggle_space(&id, cx),
            ));
        }
    } else if !source.is_safari() && source.profiles.len() > 1 {
        for p in &source.profiles {
            let on = profiles.contains(&p.id);
            let id = p.id.clone();
            out.push(chip(
                &format!("chip-{}", p.id),
                &p.name,
                p.color.as_deref(),
                on,
                cx,
                move |f, cx| f.toggle_profile(&id, cx),
            ));
        }
    }
    out
}

fn chip(
    id: &str,
    title: &str,
    dot: Option<&str>,
    on: bool,
    cx: &mut Cx,
    toggle: impl Fn(&mut ImportFlow, &mut Context<ImportFlow>) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id.to_owned()))
        .h(px(24.))
        .max_w(px(150.))
        .rounded(px(12.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .bg(color(if on {
            "rgba(255,255,255,0.22)"
        } else {
            "rgba(255,255,255,0)"
        }))
        .hover(move |d| {
            d.bg(color(if on {
                "rgba(255,255,255,0.3)"
            } else {
                "rgba(255,255,255,0.08)"
            }))
        })
        .border(px(1.))
        .border_color(color(if on {
            "rgba(255,255,255,0.28)"
        } else {
            "rgba(255,255,255,0.22)"
        }))
        .role(gpui::Role::CheckBox)
        .when_some(dot, |d, c| {
            d.child(
                div()
                    .size(px(6.))
                    .rounded(px(3.))
                    .bg(color(c))
                    .opacity(if on { 1. } else { 0.5 }),
            )
        })
        .child(
            div()
                .truncate()
                .text_size(px(11.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(if on {
                    "#FFFFFF"
                } else {
                    "rgba(255,255,255,0.5)"
                }))
                .when(!on, |d| d.line_through())
                .child(text(title)),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.handoff.flow.update(cx, |f, cx| toggle(f, cx));
            cx.stop_propagation();
        }))
        .into_any_element()
}

/// The other browsers on this Mac, small along the foot (Switcher).
fn switcher(offered: &[Leaving], selected: &str, cx: &mut Cx) -> AnyElement {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(22.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(color("rgba(255,255,255,0.6)"))
                .child("Coming from somewhere else?"),
        )
        .child(
            div()
                .flex()
                .gap(px(6.))
                .children(offered.iter().take(8).map(|b| {
                    let on = b.id == selected;
                    let id = b.id.clone();
                    div()
                        .id(SharedString::from(format!("switch-{}", b.id)))
                        .size(px(32.))
                        .rounded(px(9.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(on, |d| {
                            d.bg(color("rgba(255,255,255,0.24)"))
                                .border(px(1.))
                                .border_color(color("rgba(255,255,255,0.4)"))
                        })
                        .when(!on, |d| d.hover(|d| d.bg(color("rgba(255,255,255,0.12)"))))
                        .tooltip(bay_widgets::tooltip(b.name.clone()))
                        .role(gpui::Role::RadioButton)
                        .child(app_icon(&b.id, 22.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.handoff.chosen = Some(id.clone());
                            this.handoff.notice = None;
                            cx.notify();
                        }))
                })),
        )
        .into_any_element()
}

fn bay_content(
    view: &OnboardingView,
    phase: Phase,
    name: &str,
    ready: bool,
    cx: &mut Cx,
) -> AnyElement {
    let h = &view.handoff;
    let flow = h.flow.read(cx);
    match phase {
        Phase::Loading => light_spinner(20.),
        Phase::Empty => div()
            .flex()
            .flex_col()
            .items_center()
            .child(headline(
                "Welcome to Bay.",
                Some("No other browsers to bring things from, so you're starting fresh."),
            ))
            .child(actions(vec![
                pill("empty-continue", "Continue", true)
                    .on_click(cx.listener(|this, _, _, cx| primary(this, cx)))
                    .into_any_element(),
            ]))
            .into_any_element(),
        Phase::Handoff => {
            let cargo = if h.detail(cx) {
                flow.source
                    .as_ref()
                    .map_or_else(|| logic::USUAL_CARGO.to_owned(), |s| cargo_of(s, &flow.source_profiles, &flow.spaces))
            } else {
                logic::USUAL_CARGO.to_owned()
            };
            let subtitle = if h.near {
                "Let go to bring it over.".to_owned()
            } else if ready {
                format!("Drag {name} here, or press Return, to bring {cargo}.")
            } else {
                "Choose at least one to bring along.".to_owned()
            };
            let problem = flow.error.clone().or_else(|| h.notice.clone());
            let skip = flow.error.is_some();
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(headline("Bring it all\nto Bay.", Some(&subtitle)))
                .when_some(problem, |d, p| {
                    d.child(
                        div()
                            .mt(px(14.))
                            .max_w(px(340.))
                            .text_center()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(color("#FFC48A"))
                            .child(text(p)),
                    )
                })
                .when(skip, |d| {
                    d.child(actions(vec![
                        pill("skip-passwords", "Skip Passwords", false)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.handoff.flow.update(cx, |f, cx| f.skip_encrypted(cx))
                            }))
                            .into_any_element(),
                    ]))
                })
                .into_any_element()
        }
        Phase::Moving if h.queued.is_some() => {
            headline("Getting ready…", Some(&format!("Looking through {name}'s profiles."))).into_any_element()
        }
        Phase::Moving => div()
            .flex()
            .flex_col()
            .items_center()
            .child(headline(
                "Moving in…",
                Some(&format!("Bringing your things over from {name}. You needn't wait for it.")),
            ))
            .child(kind_pills(&flow.status))
            .child(actions(vec![
                pill("keep-setting-up", "Keep Setting Up", true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        keep_setting_up(this, cx);
                    }))
                    .into_any_element(),
            ]))
            .into_any_element(),
        Phase::Welcome => {
            let summary = flow.counts.summary();
            let failed = !flow.failures.is_empty();
            let title = if !summary.is_empty() || !failed {
                "Welcome to Bay."
            } else {
                "That didn't work"
            };
            let mut buttons = Vec::new();
            if failed {
                buttons.push(
                    pill("try-again", "Try Again", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.handoff.flow.update(cx, |f, cx| f.set_step(FlowStep::Choose, cx))
                        }))
                        .into_any_element(),
                );
            }
            buttons.push(
                pill("welcome-continue", "Continue", true)
                    .on_click(cx.listener(|this, _, _, cx| primary(this, cx)))
                    .into_any_element(),
            );
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(headline(title, Some(&logic::welcome_subtitle(&flow.counts, &flow.failures))))
                .when(!flow.notes.is_empty(), |d| {
                    d.child(
                        div()
                            .mt(px(10.))
                            .max_w(px(420.))
                            .text_center()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(color("rgba(255,255,255,0.5)"))
                            .child(text(flow.notes.join(" "))),
                    )
                })
                .child(actions(buttons))
                .into_any_element()
        }
        Phase::Window => div()
            .flex()
            .flex_col()
            .items_center()
            .child(headline(
                "Almost there",
                Some(&format!("{name} needs a little more from macOS. Finish up in the import window, then carry on here.")),
            ))
            .child(actions(vec![
                pill("window-back", "Back", false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handoff.handed_off = false;
                        cx.notify();
                    }))
                    .into_any_element(),
                pill("window-continue", "Continue", true)
                    .on_click(cx.listener(|this, _, _, cx| primary(this, cx)))
                    .into_any_element(),
            ]))
            .into_any_element(),
    }
}

/// Each kind's progress as a pill (KindPills).
fn kind_pills(status: &[(String, Status)]) -> AnyElement {
    div()
        .mt(px(18.))
        .max_w(px(440.))
        .flex()
        .flex_wrap()
        .justify_center()
        .gap(px(6.))
        .children(logic::KINDS.iter().filter_map(|(kind, title, _)| {
            let status = status.iter().find(|(k, _)| k == kind)?.1;
            let pending = status == Status::Pending;
            let symbol = match status {
                Status::Done => "checkmark",
                Status::Failed => "exclamationmark.triangle.fill",
                _ => kind_symbol(kind),
            };
            Some(
                div()
                    .h(px(26.))
                    .rounded(px(13.))
                    .pl(px(9.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .bg(color(if status == Status::Active {
                        "rgba(255,255,255,0.2)"
                    } else {
                        "rgba(255,255,255,0.1)"
                    }))
                    .child(if status == Status::Active {
                        light_spinner(12.)
                    } else {
                        Icon::new(symbol)
                            .size(10.)
                            .weight(600)
                            .color(color(match status {
                                Status::Failed => "#FFC48A",
                                Status::Pending => "rgba(255,255,255,0.45)",
                                _ => "#FFFFFF",
                            }))
                            .into_any_element()
                    })
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(if pending {
                                "rgba(255,255,255,0.45)"
                            } else {
                                "#FFFFFF"
                            }))
                            .child(text(*title)),
                    ),
            )
        }))
        .into_any_element()
}
