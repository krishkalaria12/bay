//! Onboarding (components/onboarding): Set up Bay, the first launch's steps on a card over the window
//! (OnboardingOverlay.tsx). When it starts and what each step sets are bay_runtime::onboarding's; the import step's
//! handoff runs the import window's flow (handoff.rs).

mod artwork;
mod handoff;
mod intro;
mod steps;
pub mod tour;
mod tracked;
mod ui;

use std::rc::Rc;

use bay_host::{AppHost, HostExt, Toast, host};
use bay_runtime::onboarding::{self as logic, AtLaunch, Onboarding, Step};
use bay_state::DataDir;
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, corner};
use bay_widgets::color;
use bay_widgets::ui::{ink, shadow};
use gpui::AnimationExt;
use gpui::{
    AnyView, App, AppContext, Context, Entity, FocusHandle, Global, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Window, div,
    linear_color_stop, linear_gradient, prelude::FluentBuilder, px,
};

/// The setup overlay and tour share a single session across browser windows.
#[derive(Default)]
struct Onboard {
    view: Option<Entity<OnboardingView>>,
    session: u64,
    tour: Option<Entity<tour::Tour>>,
}

impl Global for Onboard {}

fn read_saved(dir: &DataDir) -> Option<String> {
    dir.read(logic::DOC).ok().flatten()
}

/// Saves `patch` over onboarding.json, so a relaunch picks up where you were.
fn save(dir: Option<DataDir>, patch: serde_json::Value) {
    if let Some(dir) = dir {
        let doc = logic::patched(read_saved(&dir).as_deref(), &patch);
        if let Err(error) = dir.write(logic::DOC, &doc) {
            eprintln!("bay: couldn't save {}: {error}", logic::DOC);
        }
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}

/// At launch (maybeStartOnboarding): a first launch starts it, a saved one goes on, someone who already uses Bay never
/// sees it. A development build shows it only with BAY_ONBOARDING=1.
pub fn at_launch(window: Option<String>, cx: &mut App) {
    let dir = host(cx).data_dir();
    let returning = dir
        .as_ref()
        .is_some_and(|d| d.read("session.json").ok().flatten().is_some());
    let quick_start = std::env::var("BAY_QUICK_START").as_deref() == Ok("1");
    let asked = quick_start || std::env::var_os("BAY_ONBOARDING").is_some_and(|v| v == "1");
    match logic::at_launch(
        dir.as_ref().and_then(read_saved).as_deref(),
        returning,
        cfg!(debug_assertions),
        asked,
    ) {
        AtLaunch::Nothing => {}
        AtLaunch::MarkCompleted => save(dir, serde_json::json!({"completedAt": now()})),
        AtLaunch::Start {
            step,
            picked,
            fresh,
        } => {
            if fresh && window.is_some() && quick_start {
                let at = now();
                save(
                    dir,
                    serde_json::json!({"startedAt":at, "completedAt":at, "quickStart":true}),
                );
                cx.defer(move |cx| {
                    if let Some(window) = window {
                        host(cx).run_command(&window, "focusCommandBar", cx);
                    }
                });
                return;
            }
            if fresh {
                save(dir, serde_json::json!({"startedAt": now()}));
            }
            cx.defer(move |cx| show(window, step, picked, cx));
        }
    }
}

/// Set up Bay (startOnboarding): from the first step, in the focused window.
pub fn start(window: Option<String>, cx: &mut App) {
    save(
        host(cx).data_dir(),
        serde_json::json!({"introSeen": false, "quickStart":false}),
    );
    cx.defer(move |cx| show(window, logic::FIRST_STEP, Vec::new(), cx));
}

fn show(window: Option<String>, step: Step, picked: Vec<(Step, Vec<String>)>, cx: &mut App) {
    let Some(window) = window else {
        return;
    };
    let session = {
        let g = cx.default_global::<Onboard>();
        g.tour = None;
        g.session += 1;
        g.session
    };
    bay_widgets::motion::reset(ui::MOTION, "", cx);
    let state = Onboarding::new(&window, step, picked, session);
    save(host(cx).data_dir(), state.saved_patch());
    let view = cx.new(|cx| OnboardingView::new(state, cx));
    cx.default_global::<Onboard>().view = Some(view);
    host(cx).refresh(cx);
}

/// The card over the window that runs onboarding, if it's this one.
pub fn overlay(window_id: &str, cx: &App) -> Option<AnyView> {
    let g = cx.try_global::<Onboard>()?;
    if let Some(view) = &g.view
        && view.read(cx).state.window_id == window_id
    {
        return Some(view.clone().into());
    }
    g.tour
        .as_ref()
        .filter(|v| v.read(cx).window == window_id)
        .map(|v| v.clone().into())
}

pub fn start_tour(window: Option<String>, cx: &mut App) {
    if let Some(window) = window {
        cx.defer(move |cx| tour::start(&window, cx));
    }
}

fn dismiss(cx: &mut App) {
    cx.default_global::<Onboard>().view = None;
    host(cx).refresh(cx);
}

fn keep_import(
    flow: Entity<bay_parts::import::ImportFlow>,
    window: String,
    session: u64,
    cx: &mut App,
) {
    cx.default_global::<bay_parts::import::BackgroundImport>().0 = Some(flow.clone());
    let f = flow.read(cx);
    if f.step != bay_runtime::import_flow::Step::Progress {
        return;
    }
    let Some(job) = f.active_job().map(str::to_owned) else {
        return;
    };
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let finished = cx.update(|cx| {
                // A replacement job belongs to its new owner; never cancel it or show the older run's toast.
                if flow.read(cx).active_job() != Some(job.as_str()) {
                    return true;
                }
                let host = host(cx);
                if !host.store(cx).windows.contains_key(&window) {
                    // The importer is independent of the window that started it.
                    return true;
                }
                let current_session = cx.default_global::<Onboard>().session;
                let f = flow.read(cx);
                if f.step == bay_runtime::import_flow::Step::Progress {
                    return false;
                }
                if f.step != bay_runtime::import_flow::Step::Done || current_session != session {
                    return true;
                }
                let title = if f.failures.is_empty() {
                    "Moved in"
                } else {
                    "Some of your things didn’t move in"
                };
                let summary = f.counts.summary();
                let mut toast = Toast::new("checkmark", title);
                if !summary.is_empty() {
                    toast = toast.message(format!(
                        "{} came along.",
                        bay_runtime::import_flow::listed(&summary)
                    ));
                }
                let open = host.clone();
                host.toast(
                    cx,
                    &window,
                    toast.action("View import", move |cx| open.import(None, cx)),
                );
                true
            });
            if finished {
                break;
            }
        }
    })
    .detach();
}

/// The dev harness's `{"app": "onboarding", …}`: `"do": "start"` starts it; `"go": "<step>"` shows a step; the rest
/// reach the shown step (OnboardingView::dev).
pub fn dev(command: serde_json::Value, cx: &mut App) {
    let arg = |k: &str| command.get(k).and_then(|v| v.as_str());
    let g = cx.default_global::<Onboard>();
    let (tour, view) = (g.tour.clone(), g.view.clone());
    let window = host(cx).store(cx).resolve_window_id(None);
    match arg("do") {
        Some("tour") => {
            if let Some(window) = window {
                tour::start(&window, cx);
            }
        }
        Some("tourNext") => {
            if let Some(view) = tour {
                view.update(cx, |v, cx| v.step(1, cx));
            }
        }
        Some("start") => {
            if window.is_some() {
                let step = arg("step")
                    .and_then(Step::parse)
                    .unwrap_or(logic::FIRST_STEP);
                show(window, step, Vec::new(), cx);
            }
        }
        _ => {
            if let Some(view) = view {
                view.update(cx, |view, cx| view.dev(&command, cx));
            }
        }
    }
}

/// Where onboarding is, for the dev harness.
pub fn describe(cx: &App) -> serde_json::Value {
    let Some(view) = cx.try_global::<Onboard>().and_then(|g| g.view.clone()) else {
        return cx.try_global::<Onboard>().and_then(|g| g.tour.clone()).map_or(serde_json::Value::Null, |v| serde_json::json!({"step":"tour", "window": v.read(cx).window, "index": v.read(cx).index}));
    };
    let view = view.read(cx);
    serde_json::json!({
        "window": view.state.window_id,
        "step": if view.intro.is_some() { "intro" } else { view.state.step.name() },
        "picked": view.state.postcard_lines(),
        "import": view.handoff.flow.read(cx).describe(),
        "phase": format!("{:?}", view.handoff.phase(cx)),
        "motion": view.handoff.describe_motion(),
        "intro":view.intro.as_ref().map(intro::Intro::describe),
    })
}

/// The appearance setting, or the window's own for "auto": the store changes before the system tells the window.
fn is_dark(window: &Window, cx: &App) -> bool {
    match host(cx).store(cx).settings.str("appearance") {
        Some("light") => false,
        Some("dark") => true,
        _ => matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ),
    }
}

/// The look of a browser window's space, for what setup and the tour draw over it.
fn window_theme(window_id: &str, window: &Window, cx: &App) -> Rc<Theme> {
    let look = bay_theme::LookInputs {
        app_dark: is_dark(window, cx),
        contrast: bay_platform::a11y::increase_contrast(),
        ..Default::default()
    };
    let host = host(cx);
    bay_theme::theme_for_rc(&bay_theme::theme_key(
        host.store(cx),
        Some(window_id),
        None,
        &look,
    ))
}

/// What's behind the card: the space's colors, mostly under the page's. It's opaque, so nothing of the window shows.
fn background(theme: &Theme) -> gpui::Div {
    let [top, bottom] = &theme.window_tint;
    let veil = if theme.dark {
        gpui::black().opacity(0.7)
    } else {
        gpui::white().opacity(0.82)
    };
    div()
        .absolute()
        .inset_0()
        .bg(linear_gradient(
            180.,
            linear_color_stop(color(top), 0.),
            linear_color_stop(color(bottom), 1.),
        ))
        .child(div().size_full().bg(veil))
}

/// The card's edge.
const EDGE: f32 = 1.;

/// The overlay: setup's own background over the whole window, and the step's card on it.
struct OnboardingView {
    host: Rc<dyn AppHost>,
    pub state: Onboarding,
    focus: FocusHandle,
    /// What had the keyboard is gone from the card, so the card takes it back.
    refocus: bool,
    /// The import step's handoff, kept for the whole of onboarding so its import can carry on behind later steps.
    handoff: handoff::Handoff,
    /// The steps' own choices while they show.
    steps: steps::StepState,
    default_request: Option<gpui::Task<()>>,
    intro: Option<intro::Intro>,
    card_progress: std::rc::Rc<std::cell::Cell<f32>>,
    presence_progress: std::rc::Rc<std::cell::Cell<f32>>,
    exit_from: (f32, f32),
    /// How opaque the overlay starts: it fades in over the window, but follows the intro at once.
    enter_from: f32,
}

impl OnboardingView {
    fn new(state: Onboarding, cx: &mut Context<Self>) -> Self {
        let host = host(cx);
        host.observe(cx).detach();
        let handoff = handoff::Handoff::new(cx);
        let steps = steps::StepState::new(host.store(cx), &state, host.sharing());
        let reduced = cx.reduce_motion()
            || bay_platform::services::ask("onboarding.reduceMotion", &serde_json::json!({}))
                == true;
        let intro = logic::intro_music_muted(
            host.data_dir().as_ref().and_then(read_saved).as_deref(),
            state.step,
            reduced,
        )
        .map(|muted| intro::Intro::new(state.session, muted));
        Self {
            host,
            state,
            focus: cx.focus_handle(),
            refocus: false,
            handoff,
            steps,
            default_request: None,
            intro,
            card_progress: Default::default(),
            presence_progress: Default::default(),
            exit_from: (1., 1.),
            enter_from: 0.,
        }
    }

    fn finish_intro(&mut self, cx: &mut Context<Self>) {
        if self.end_intro(cx) {
            save(self.host.data_dir(), serde_json::json!({"introSeen": true}));
            cx.notify();
        }
    }

    /// Drops the intro and its sweep's last frame; false when there was none.
    fn end_intro(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(intro) = self.intro.take() else {
            return false;
        };
        intro.release(cx);
        self.enter_from = 1.;
        self.refocus = true;
        true
    }

    fn go(&mut self, step: Step, cx: &mut Context<Self>) {
        self.finish_intro(cx);
        self.default_request = None;
        self.handoff.cancel_drop();
        self.state.step = step;
        self.refocus = true;
        self.steps = steps::StepState::new(self.host.store(cx), &self.state, self.host.sharing());
        save(self.host.data_dir(), self.state.saved_patch());
        cx.notify();
    }

    /// Continue with what the step set (`Some`), or Skip (`None`).
    pub fn advance(&mut self, picked: Option<Vec<String>>, cx: &mut Context<Self>) {
        if self.state.advance(picked) {
            let mut step = self.state.step;
            if step == Step::DefaultBrowser && self.defer_default(cx) {
                step = Step::Outro;
            }
            self.go(step, cx);
        } else {
            self.finish(cx);
        }
    }

    fn defer_default(&self, cx: &App) -> bool {
        std::env::var("BAY_QUICK_START").as_deref() == Ok("1")
            && logic::history_of(self.host.store(cx), &self.state.window_id).is_empty()
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.state.back();
        if self.state.step == Step::DefaultBrowser && self.defer_default(cx) {
            self.state.back();
        }
        let step = self.state.step;
        self.go(step, cx);
    }

    /// Leave setup immediately and give the command bar the keyboard.
    fn browse(&mut self, cx: &mut Context<Self>) {
        save(
            self.host.data_dir(),
            serde_json::json!({"quickStart":true, "completedAt":now()}),
        );
        self.end_intro(cx);
        let window = self.state.window_id.clone();
        cx.defer(move |cx| {
            dismiss(cx);
            host(cx).run_command(&window, "focusCommandBar", cx);
        });
    }

    pub fn finish(&mut self, cx: &mut Context<Self>) {
        if self.state.leaving {
            return;
        }
        self.default_request = None;
        self.handoff.cancel_drop();
        save(
            self.host.data_dir(),
            serde_json::json!({"completedAt": now()}),
        );
        self.end_intro(cx);
        if self.handoff.background
            || self.handoff.flow.read(cx).step == bay_runtime::import_flow::Step::Done
        {
            keep_import(
                self.handoff.flow.clone(),
                self.state.window_id.clone(),
                self.state.session,
                cx,
            );
        }
        self.state.leaving = true;
        self.exit_from = (self.card_progress.get(), self.presence_progress.get());
        let session = self.state.session;
        let tour_after = self.state.tour_after;
        let window = self.state.window_id.clone();
        cx.notify();
        let duration = if cx.reduce_motion() { 0 } else { 420 };
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(duration))
                .await;
            cx.update(|cx| {
                let current = cx
                    .try_global::<Onboard>()
                    .and_then(|g| g.view.as_ref())
                    .map(|v| v.read(cx).state.session);
                if current != Some(session) {
                    return;
                }
                dismiss(cx);
                if tour_after {
                    tour::start(&window, cx);
                }
            });
        })
        .detach();
    }

    fn dev(&mut self, command: &serde_json::Value, cx: &mut Context<Self>) {
        let arg = |k: &str| command.get(k).and_then(|v| v.as_str()).unwrap_or("");
        if arg("do") == "skipIntro" {
            return intro::skip(self, cx);
        }
        if let Some(step) = Step::parse(arg("go")) {
            return self.go(step, cx);
        }
        match arg("do") {
            "continue" => self.primary(cx),
            "keepSettingUp"
                if self.state.step == Step::Import
                    && self.handoff.phase(cx) == bay_runtime::import_flow::Phase::Moving =>
            {
                handoff::keep_setting_up(self, cx)
            }
            "skip" => self.skip(cx),
            "back" => self.back(cx),
            "finish" => self.finish(cx),
            _ => {
                if self.state.step == Step::Import {
                    self.handoff.dev(command, cx);
                } else {
                    steps::dev(self, command, cx);
                }
            }
        }
    }

    /// Return, or the step's Continue.
    fn primary(&mut self, cx: &mut Context<Self>) {
        if self.state.step == Step::Import {
            handoff::primary(self, cx);
        } else {
            steps::continue_step(self, cx);
        }
    }

    /// Gives the card the keyboard when nothing on it has it.
    fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.refocus) || !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    fn skip(&mut self, cx: &mut Context<Self>) {
        if self.state.step == Step::Personalize {
            let w = self.state.window_id.clone();
            let look = self.steps.look.clone();
            self.host.edit(cx, |b| logic::restore_look(b, &w, &look));
        }
        self.advance(None, cx);
    }

    /// Return goes on to the next step, unless a control has the keyboard: that answers Return itself. Tab keeps to the
    /// card.
    fn key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt || self.state.leaving {
            return;
        }
        match event.keystroke.key.as_str() {
            "tab" => window.focus_next_in(&self.focus, modifiers.shift, cx),
            "escape" if self.intro.is_some() => intro::skip(self, cx),
            // Held down, it would run through the steps.
            "enter" if self.focus.is_focused(window) && !event.is_held => {
                if self.intro.is_some() {
                    intro::skip(self, cx);
                } else {
                    self.primary(cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for OnboardingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = window_theme(&self.state.window_id, window, cx);
        let roles = theme.roles(Ground::Page);
        let root = div()
            .id("onboarding")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .absolute()
            .inset_0()
            .occlude()
            .child(background(&theme));
        if self.intro.is_some() {
            let intro = intro::render(self, &roles, window, cx);
            self.keep_keyboard(window, cx);
            return root.child(intro).into_any_element();
        }
        let viewport = window.viewport_size();
        let (card_w, card_h, margin) = logic::CARD;
        let width = card_w.min((f32::from(viewport.width) - margin * 2.).max(0.));
        let height = card_h.min((f32::from(viewport.height) - margin * 2.).max(0.));
        let leaving = self.state.leaving;
        let body = match self.state.step {
            Step::Import => handoff::render(
                self,
                (width - EDGE * 2.).max(0.),
                (height - EDGE * 2.).max(0.),
                window,
                cx,
            ),
            _ => steps::render(self, &roles, window, cx),
        };
        self.keep_keyboard(window, cx);
        let status = (self.state.step != Step::Import)
            .then(|| handoff::background_status(self, &theme, cx))
            .flatten();
        let bottom = ((f32::from(viewport.height) - height) / 2. - 40.).max(6.);
        // The card comes in once, as the intro ends (the steps reveal their own parts).
        let key = format!("onboarding-card-{}-{leaving}", self.state.session);
        let card_progress = self.card_progress.clone();
        let presence_progress = self.presence_progress.clone();
        let (card_from, presence_from) = self.exit_from;
        let presence_enter = self.enter_from;
        root
            // The font's own line height.
            .line_height(gpui::relative(1.2))
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.start_window_move()
            })
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("onboarding-card")
                    .w(px(width))
                    .h(px(height))
                    .role(gpui::Role::Dialog)
                    .aria_label("Set Up Bay")
                    .rounded(px(corner::PALETTE))
                    .overflow_hidden()
                    .bg(ink(roles.ground[0]))
                    .border(px(EDGE))
                    .border_color(ink(roles.panel_edge))
                    .shadow(shadow(Depth::Modal, roles.dark))
                    // A click leaves the keyboard with the card, so Return still goes on to the next step.
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(body)
                    .with_animation(
                        gpui::ElementId::Name(key.into()),
                        // In on Animated's spring (tension 60, friction 9); out over 420 ms, easing in (cubic).
                        gpui::Animation::new(std::time::Duration::from_millis(if leaving {
                            420
                        } else {
                            700
                        }))
                        .with_easing(move |t| {
                            if leaving {
                                t.powi(3)
                            } else {
                                bay_runtime::motion::Spring::tension(60., 9.)
                                    .progress(f64::from(t) * 0.7)
                                    as f32
                            }
                        }),
                        move |d, t| {
                            let card = if leaving {
                                card_from + (2. - card_from) * t
                            } else {
                                t
                            };
                            card_progress.set(card);
                            bay_widgets::motion_probe::sample("onboarding-card", card);
                            d.opacity(if card <= 1. { card } else { 2. - card }.clamp(0., 1.))
                                .relative()
                                .top(px((1. - card).max(0.) * 24.))
                                .scale(0.97 + 0.03 * card)
                        },
                    ),
            )
            .when_some(status, |d, status| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(bottom))
                        .flex()
                        .justify_center()
                        .child(status),
                )
            })
            .with_animation(
                gpui::ElementId::Name(
                    format!("onboarding-in-{}-{leaving}", self.state.session).into(),
                ),
                gpui::Animation::new(std::time::Duration::from_millis(if leaving {
                    420
                } else {
                    260
                }))
                .with_easing(move |t| {
                    if leaving {
                        t.powi(3)
                    } else {
                        1. - (1. - t).powi(2)
                    }
                }),
                move |d, t| {
                    let opacity = if leaving {
                        presence_from * (1. - t)
                    } else {
                        presence_enter + (1. - presence_enter) * t
                    };
                    presence_progress.set(opacity);
                    bay_widgets::motion_probe::sample("onboarding-presence", opacity);
                    d.opacity(opacity)
                },
            )
            .into_any_element()
    }
}
