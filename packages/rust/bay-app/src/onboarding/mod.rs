//! Onboarding (components/onboarding): Set up Bay, the first launch's steps on a card over the window
//! (OnboardingOverlay.tsx). When it starts and what each step sets are bay_runtime::onboarding's; the import step's
//! handoff runs the import window's flow (handoff.rs). The intro and tour use the same copy, shader and music as the React app.

mod handoff;
mod intro;
mod steps;
pub(crate) mod tour;
mod tracked;
mod tween;
mod ui;

use bay_runtime::onboarding::{self as logic, AtLaunch, Onboarding, Step};
use gpui::AnimationExt;
use gpui::{
    AnyView, App, AppContext, Context, Entity, FocusHandle, Global, InteractiveElement,
    IntoElement, ParentElement, Render, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::app::Shell;
pub use ui::Colors;

/// The onboarding shown now, and the shell it sets up.
#[derive(Default)]
struct Onboard {
    shell: Option<Entity<Shell>>,
    view: Option<Entity<OnboardingView>>,
    session: u64,
    tour: Option<Entity<tour::Tour>>,
}

impl Global for Onboard {}

fn data_dir() -> Option<bay_state::DataDir> {
    crate::app::data_dir()
}

fn read_saved() -> Option<String> {
    data_dir().and_then(|d| d.read(logic::DOC).ok().flatten())
}

/// Saves `patch` over onboarding.json, so a relaunch picks up where you were.
pub fn save(patch: serde_json::Value) {
    if let Some(dir) = data_dir() {
        let doc = logic::patched(read_saved().as_deref(), &patch);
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
pub fn at_launch(shell: &Shell, cx: &mut Context<Shell>) {
    let entity = cx.entity();
    crate::import::attach(&entity, cx);
    cx.default_global::<Onboard>().shell = Some(entity);
    let returning = data_dir().is_some_and(|d| d.read("session.json").ok().flatten().is_some());
    let asked = std::env::var_os("BAY_ONBOARDING").is_some_and(|v| v == "1");
    match logic::at_launch(
        read_saved().as_deref(),
        returning,
        cfg!(debug_assertions),
        asked,
    ) {
        AtLaunch::Nothing => {}
        AtLaunch::MarkCompleted => save(serde_json::json!({"completedAt": now()})),
        AtLaunch::Start {
            step,
            picked,
            fresh,
        } => {
            if fresh {
                save(serde_json::json!({"startedAt": now()}));
            }
            let window = shell.store.resolve_window_id(None);
            cx.defer(move |cx| show(window, step, picked, cx));
        }
    }
}

/// Set up Bay (startOnboarding): from the first step, in the focused window.
pub fn start(shell: &Shell, _step: Option<Step>, cx: &mut App) {
    let window = shell.store.resolve_window_id(None);
    save(serde_json::json!({"introSeen": false}));
    cx.defer(move |cx| show(window, logic::FIRST_STEP, Vec::new(), cx));
}

fn show(window: Option<String>, step: Step, picked: Vec<(Step, Vec<String>)>, cx: &mut App) {
    let Some(window) = window else {
        return;
    };
    let Some(shell) = cx.default_global::<Onboard>().shell.clone() else {
        return;
    };
    let session = {
        let g = cx.default_global::<Onboard>();
        g.tour = None;
        g.session += 1;
        g.session
    };
    let state = Onboarding::new(&window, step, picked, session);
    save(state.saved_patch());
    let view = cx.new(|cx| OnboardingView::new(shell.clone(), state, cx));
    cx.default_global::<Onboard>().view = Some(view);
    shell.update(cx, |_, cx| cx.notify());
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

pub fn start_tour(shell: &Shell, cx: &mut App) {
    if let Some(window) = shell.store.resolve_window_id(None) {
        cx.defer(move |cx| tour::start(&window, cx));
    }
}

fn dismiss(cx: &mut App) {
    let shell = cx.default_global::<Onboard>().shell.clone();
    cx.default_global::<Onboard>().view = None;
    if let Some(shell) = shell {
        shell.update(cx, |_, cx| cx.notify());
    }
}

fn keep_import(
    flow: Entity<crate::import::flow::ImportFlow>,
    window: String,
    session: u64,
    cx: &mut App,
) {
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
                let shell = cx.default_global::<Onboard>().shell.clone();
                let open = shell
                    .as_ref()
                    .is_some_and(|s| s.read(cx).store.windows.contains_key(&window));
                if !open {
                    flow.update(cx, |f, _| f.cancel());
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
                    "Some of your things didn't move in"
                };
                let summary = f.counts.summary();
                let mut toast = crate::capture::toast::Toast::new("checkmark", title);
                if !summary.is_empty() {
                    toast = toast.message(format!(
                        "{} came along.",
                        bay_runtime::import_flow::listed(&summary)
                    ));
                }
                crate::capture::toast::show(cx, &window, toast);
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
    let arg = |k: &str| command.get(k).and_then(|v| v.as_str()).map(str::to_owned);
    if arg("do").as_deref() == Some("tour") {
        if let Some(shell) = cx.default_global::<Onboard>().shell.clone() {
            let window = shell.read(cx).store.resolve_window_id(None);
            if let Some(window) = window {
                tour::start(&window, cx);
            }
        }
        return;
    }
    if arg("do").as_deref() == Some("tourNext") {
        if let Some(view) = cx.default_global::<Onboard>().tour.clone() {
            view.update(cx, |v, cx| v.step(1, cx));
        }
        return;
    }
    if arg("do").as_deref() == Some("start") {
        let Some(shell) = cx.default_global::<Onboard>().shell.clone() else {
            return;
        };
        let window = shell.read(cx).store.resolve_window_id(None);
        let step = arg("step")
            .and_then(|s| Step::parse(&s))
            .unwrap_or(logic::FIRST_STEP);
        return show(window, step, Vec::new(), cx);
    }
    if let Some(view) = cx.default_global::<Onboard>().view.clone() {
        view.update(cx, |view, cx| view.dev(&command, cx));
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

/// The overlay: the window dimmed behind the card, and the step on it.
pub struct OnboardingView {
    shell: Entity<Shell>,
    pub state: Onboarding,
    focus: FocusHandle,
    /// The import step's handoff, kept for the whole of onboarding so its import can carry on behind later steps.
    handoff: handoff::Handoff,
    /// The steps' own choices while they show.
    steps: steps::StepState,
    intro: Option<intro::Intro>,
    card_progress: std::rc::Rc<std::cell::Cell<f32>>,
    presence_progress: std::rc::Rc<std::cell::Cell<f32>>,
    exit_from: (f32, f32),
}

impl OnboardingView {
    fn new(shell: Entity<Shell>, state: Onboarding, cx: &mut Context<Self>) -> Self {
        cx.observe(&shell, |_, _, cx| cx.notify()).detach();
        let handoff = handoff::Handoff::new(shell.clone(), cx);
        let steps = steps::StepState::new(&shell.read(cx).store, &state);
        let seen = read_saved()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .is_some_and(|s| s["introSeen"] == true);
        let reduced = cx.reduce_motion()
            || crate::platform::services::ask("onboarding.reduceMotion", &serde_json::json!({}))
                == true;
        let intro = (crate::platform::capabilities::CURRENT.mac_integration
            && state.step == logic::FIRST_STEP
            && !seen
            && !reduced)
            .then(|| intro::Intro::new(state.session));
        Self {
            shell,
            state,
            focus: cx.focus_handle(),
            handoff,
            steps,
            intro,
            card_progress: Default::default(),
            presence_progress: Default::default(),
            exit_from: (1., 1.),
        }
    }

    fn finish_intro(&mut self, cx: &mut Context<Self>) {
        if self.intro.take().is_some() {
            save(serde_json::json!({"introSeen": true}));
            cx.notify();
        }
    }

    fn go(&mut self, step: Step, cx: &mut Context<Self>) {
        self.finish_intro(cx);
        self.state.step = step;
        self.steps = steps::StepState::new(&self.shell.read(cx).store, &self.state);
        save(self.state.saved_patch());
        cx.notify();
    }

    /// Continue with what the step set (`Some`), or Skip (`None`).
    pub fn advance(&mut self, picked: Option<Vec<String>>, cx: &mut Context<Self>) {
        if self.state.advance(picked) {
            let step = self.state.step;
            self.go(step, cx);
        } else {
            self.finish(cx);
        }
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.state.back();
        let step = self.state.step;
        self.go(step, cx);
    }

    /// Get Started: done for good, and the card leaves.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        if self.state.leaving {
            return;
        }
        save(serde_json::json!({"completedAt": now()}));
        self.intro = None;
        if self.handoff.background {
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

    fn skip(&mut self, cx: &mut Context<Self>) {
        if self.state.step == Step::Personalize {
            let w = self.state.window_id.clone();
            let look = self.steps.look.clone();
            crate::app::update_store(&self.shell, cx, |b| logic::restore_look(b, &w, &look));
        }
        self.advance(None, cx);
    }

    /// The appearance setting, or the window's own for "auto" (useTheme().dark): the store changes before AppKit
    /// tells the window, and this view re-renders on the store.
    fn dark(&self, window: &Window, cx: &App) -> bool {
        match self.shell.read(cx).store.settings.str("appearance") {
            Some("light") => false,
            Some("dark") => true,
            _ => matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ),
        }
    }
}

impl OnboardingView {
    /// What React's fullScreenUI material shows of the window under the overlay: the window, blurred. A within-window
    /// material can't sample GPUI's own drawing (it shows the empty material instead), so this paints the blurred
    /// window's colours: the space's window tint, top to bottom, mostly under its page card.
    fn blurred_window(&self, dark: bool, cx: &App) -> gpui::Div {
        let b = &self.shell.read(cx).store;
        let space = b
            .windows
            .get(&self.state.window_id)
            .and_then(|w| b.spaces.get(&w.space_id));
        let theme = bay_theme::theme_for(&bay_theme::space_theme_key(space, dark, false));
        let [top, bottom] = &theme.window_tint;
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(bay_widgets::color(top), 0.),
                gpui::linear_color_stop(bay_widgets::color(bottom), 1.),
            ))
            .child(
                div()
                    .size_full()
                    .bg(bay_widgets::color(&theme.card))
                    // Measured against the reference's light and dark backdrops.
                    .opacity(if dark { 0.5 } else { 0.8 }),
            )
    }
}

impl Render for OnboardingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Colors::of(self.dark(window, cx));
        if self.intro.is_some() {
            let intro = intro::render(self, &colors, window, cx);
            let backdrop = if cfg!(target_os = "macos") {
                gpui::visual_effect(gpui::VisualEffectMaterial::FullScreenUi)
                    .blending(gpui::VisualEffectBlending::WithinWindow)
                    .state(gpui::VisualEffectState::Active)
                    .absolute()
                    .inset_0()
                    .into_any_element()
            } else {
                self.blurred_window(colors.dark, cx).into_any_element()
            };
            return div()
                .id("onboarding")
                .absolute()
                .inset_0()
                .child(backdrop)
                .child(div().absolute().inset_0().bg(colors.overlay))
                .child(intro)
                .into_any_element();
        }
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let viewport = window.viewport_size();
        let (card_w, card_h, margin) = logic::CARD;
        let width = card_w.min((f32::from(viewport.width) - margin * 2.).max(0.));
        let height = card_h.min((f32::from(viewport.height) - margin * 2.).max(0.));
        let leaving = self.state.leaving;
        let body = match self.state.step {
            Step::Import => handoff::render(
                self,
                (width - 1.).max(0.),
                (height - 1.).max(0.),
                window,
                cx,
            ),
            _ => steps::render(self, &colors, window, cx),
        };
        let status = (self.state.step != Step::Import)
            .then(|| handoff::background_status(self, cx))
            .flatten();
        let bottom = ((f32::from(viewport.height) - height) / 2. - 40.).max(6.);
        // The card comes in once, as the intro ends (the steps reveal their own parts).
        let key = format!("onboarding-card-{}-{leaving}", self.state.session);
        let card_progress = self.card_progress.clone();
        let presence_progress = self.presence_progress.clone();
        let (card_from, presence_from) = self.exit_from;
        div()
            .id("onboarding")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" && this.state.step == Step::Import {
                    this.primary(cx);
                }
            }))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            // React Native's Text takes the font's own line height where a style gives none.
            .line_height(gpui::relative(1.2))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.start_window_move()
            })
            .flex()
            .items_center()
            .justify_center()
            .child(self.blurred_window(colors.dark, cx))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(colors.overlay),
            )
            .child(
                div()
                    .id("onboarding-card")
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(20.))
                    .overflow_hidden()
                    .bg(colors.card)
                    .border(px(0.5))
                    .border_color(colors.card_border)
                    .shadow(vec![gpui::BoxShadow {
                        color: gpui::hsla(0., 0., 0., 0.28),
                        offset: gpui::point(px(0.), px(18.)),
                        blur_radius: px(40.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                            crate::motion::probe::sample("onboarding-card", card);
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
                    let opacity = if leaving { presence_from * (1. - t) } else { t };
                    presence_progress.set(opacity);
                    crate::motion::probe::sample("onboarding-presence", opacity);
                    d.opacity(opacity)
                },
            )
            .into_any_element()
    }
}
