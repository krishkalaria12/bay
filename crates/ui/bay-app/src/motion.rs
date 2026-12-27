//! The app's motion: the trackpad's taps, tab tear-off, and what each window animates on its own.

use bay_runtime::library::lists::{fits_sidebar, public_window};
use bay_runtime::space_switcher::Swipe;

mod tear_off;
#[cfg(feature = "harness")]
pub use tear_off::{describe, dev};
pub use tear_off::{end_drag, grow_window, prepare_drag};

pub use bay_widgets::clock::now;

/// A trackpad tap: "alignment" (a detent), "levelChange" (a threshold) or "generic".
pub fn haptic(pattern: &str) {
    crate::platform::desktop::haptic(pattern);
}

/// What a browser window animates on its own: the spaces' pager and a download's flight to the Library button.
pub struct WindowMotion {
    pub library: crate::sidebar::library_slide::LibrarySlide,
    pub sidebar_dock: Option<bay_runtime::sidebar_motion::Slide>,
    pub sidebar_peek: bay_runtime::sidebar_motion::Slide,
    pub sidebar_settling: bay_runtime::sidebar_motion::Settling,
    /// The spaces two fingers page between (SpaceSwipe.tsx with NNPager).
    pub pager: bay_runtime::motion::Pager,
    /// The width a space's page takes (the sidebar's).
    pub page_width: f32,
    /// The window's colours on their way to another page's.
    pub page_fade: bay_theme::fade::PageFade,
    swipe: Swipe,
    // The list can consume the first delta before the sidebar knows the gesture's axis.
    initial_scroll: gpui::Point<gpui::Pixels>,
    // A missing lift can also be a long pause. Remember the original page
    // until a real lift, momentum or the next gesture resolves the ambiguity.
    paused_from: Option<usize>,
    swipe_timeout: Option<gpui::Task<()>>,
    /// The space the pager last followed: a switch made elsewhere slides there, a reorder doesn't.
    space: Option<String>,
    /// Only the last consumed start, so restoring history and progress ticks stay quiet.
    seen: Option<String>,
    flight: Option<Flight>,
}

/// A download on its way to the Library button: its file, when it set off, and whether it only lands (reduced motion).
struct Flight {
    id: String,
    path: String,
    status: String,
    at: f64,
    still: bool,
}

impl Default for WindowMotion {
    fn default() -> Self {
        Self {
            library: Default::default(),
            sidebar_dock: None,
            sidebar_peek: bay_runtime::sidebar_motion::Slide::new(0.),
            sidebar_settling: Default::default(),
            pager: bay_runtime::motion::Pager::new(0, 1),
            page_width: 250.,
            page_fade: Default::default(),
            swipe: Swipe::Idle,
            initial_scroll: Default::default(),
            paused_from: None,
            swipe_timeout: None,
            space: None,
            seen: None,
            flight: None,
        }
    }
}

impl WindowMotion {
    /// How far the pages are from the space shown, in pages (negative: toward the space before).
    pub fn pager_offset(&self) -> f64 {
        self.pager.position - self.pager.selected as f64
    }

    /// The pages in view beside the shown space's, as slots from it: one while paging to a neighbour, two while a
    /// switch slides past the spaces between.
    pub fn pager_neighbours(&self) -> impl Iterator<Item = isize> {
        let offset = self.pager_offset();
        (offset.floor() as isize..=offset.ceil() as isize).filter(|d| *d != 0)
    }
}

fn scroll_delta(event: &gpui::ScrollEvent) -> (f64, f64) {
    let delta = event.delta.pixel_delta(gpui::px(20.));
    (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)))
}

// Synthesized scroll events can carry a zero timestamp for every sample.
fn sample_time(event: &gpui::ScrollEvent) -> f64 {
    event
        .timestamp
        .filter(|t| !t.is_zero())
        .map_or_else(now, |t| t.as_secs_f64())
}

/// The window's space and the spaces in order, for its pager (none in a private window).
fn space_index(b: &bay_state::Browser, window_id: &str) -> Option<(usize, usize)> {
    let space = &b.windows.get(window_id)?.space_id;
    let spaces = b.window_spaces(window_id);
    let at = spaces.iter().position(|id| id == space)?;
    Some((at, spaces.len()))
}

impl crate::window::BrowserWindow {
    /// Anything in the window still moving: it keeps asking for frames until it lands.
    pub fn animating(&mut self, cx: &mut gpui::App) -> bool {
        crate::live::motion::reduce_motion(cx.reduce_motion());
        let now = now();
        self.watch_downloads(cx);
        if self.motion.flight.as_ref().is_some_and(|flight| {
            (cx.reduce_motion() && !flight.still)
                || now - flight.at > bay_runtime::motion::DOWNLOAD_FLIGHT_SECONDS
        }) {
            self.motion.flight = None;
        }
        if self.sidebar.clear.as_ref().is_some_and(|c| !c.moving(now)) {
            self.sidebar.clear = None;
        }
        let shell = self.shell.read(cx);
        crate::tab_strip::moving(&self.id)
            || self.sidebar.rows.moving(now)
            || self.sidebar.badges.moving(now)
            || self.sidebar.clear.is_some()
            || self.sidebar.spaces.moving(now)
            || crate::little_bay::moving(&self.id)
            || (self.motion.pager.moving() && !self.motion.pager.tracking())
            || self.motion.flight.is_some()
            || self.motion.page_fade.moving(now)
            || crate::live::motion::moving(&self.id)
            || bay_widgets::motion::moving(&self.id, cx)
            || crate::toast::moving(&self.id, cx)
            || crate::peek::moving(&self.id, cx)
            || crate::tidy::divider::waving(&shell.store, &self.id, cx)
            || shell.shown_tabs(&self.id).iter().any(|t| {
                shell
                    .nav_swipes
                    .get(t)
                    .is_some_and(|s| s.capsule.moving(now))
            })
    }

    /// The pager follows the store's space: a switch made elsewhere slides there, anything else waits until the
    /// pager isn't moving.
    pub fn sync_pager(&mut self, cx: &gpui::App) {
        let b = &self.shell.read(cx).store;
        let Some((at, count)) = space_index(b, &self.id) else {
            return;
        };
        let space = &b.window_spaces(&self.id)[at];
        let switched = self.motion.space.as_ref().is_some_and(|s| s != space);
        if self.motion.space.as_ref() != Some(space) {
            self.motion.space = Some(space.clone());
        }
        if switched && !cx.reduce_motion() {
            self.motion.pager.follow(at, count, now());
        } else {
            self.motion.pager.sync(at, count);
        }
    }

    fn library_edge(&self, cx: &gpui::App) -> bool {
        let b = &self.shell.read(cx).store;
        matches!(space_index(b, &self.id), Some((0, _)))
            && public_window(b, &self.id)
            && fits_sidebar(b, &self.id)
    }

    /// Only the start is hit-tested. The window captures the rest so moving
    /// pages, overlays or a pointer crossing the sidebar edge cannot lose the lift.
    pub fn begin_swipe(&mut self, event: &gpui::ScrollEvent, cx: &mut gpui::Context<Self>) {
        let Some((_, count)) = space_index(&self.shell.read(cx).store, &self.id) else {
            return;
        };
        if count == 1
            && !self.library_edge(cx)
            && crate::library::sidebar_section(&self.id, cx).is_none()
        {
            return;
        }
        // A short flick can deliver all its travel in Began and go straight to Ended.
        self.motion.paused_from = None;
        self.motion.swipe.begin(0., 0.);
        if self.track_swipe(event, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn track_swipe(&mut self, event: &gpui::ScrollEvent, cx: &mut gpui::Context<Self>) -> bool {
        let (dx, dy) = scroll_delta(event);
        let starting = self.motion.swipe.travel().is_none();
        let Some(travel) = self.motion.swipe.push(dx, dy) else {
            return false;
        };
        if !starting && dx == 0. {
            return true;
        }
        let width = f64::from(self.motion.page_width);
        if starting {
            let open = crate::library::sidebar_section(&self.id, cx).is_some();
            // A resumed Space swipe has already chosen its neighbours.
            if open || (self.motion.paused_from.is_none() && self.library_edge(cx)) {
                if !open {
                    self.sidebar.scroll.set_offset(self.motion.initial_scroll);
                }
                self.motion.library.begin(open, width, now());
            }
        }
        let sample = sample_time(event);
        if self.motion.library.track(travel) {
            // Reversing across the first Space puts its rows back under the Library.
            if self.motion.pager.tracking() {
                self.motion.pager.track(0., sample);
            }
            // A pause is not a lift. Never open the Library on a timer. If the
            // platform loses the end event, put the preview away.
            self.motion.swipe_timeout = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let _ = view.update(cx, |this, cx| this.cancel_swipe(cx));
            }));
            return true;
        }
        if !self.motion.pager.tracking() {
            self.shell
                .update(cx, |shell, cx| shell.set_space_swiping(&self.id, true, cx));
            self.sync_pager(cx);
            match self.motion.paused_from {
                Some(origin) => self.motion.pager.resume(width, origin),
                None => self.motion.pager.begin(width),
            }
        }
        self.motion.pager.track(travel, sample);

        // A brief hold with fingers down can be silent for several hundred
        // milliseconds. Keep tracking through it. A lift or momentum settles
        // immediately, and this fallback handles a missing end event.
        const LOST_SWIPE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(350);
        self.motion.swipe_timeout = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(LOST_SWIPE_TIMEOUT).await;
            let _ = view.update(cx, |this, cx| {
                let origin = this
                    .motion
                    .paused_from
                    .unwrap_or(this.motion.pager.selected);
                if this.finish_swipe(sample, false, cx) {
                    this.motion.paused_from = Some(origin);
                    crate::diagnostics::hit("space_swipes_recovered");
                    cx.notify();
                }
            });
        }));
        true
    }

    fn finish_swipe(&mut self, sample: f64, cancelled: bool, cx: &mut gpui::Context<Self>) -> bool {
        self.motion.swipe_timeout = None;
        self.motion.paused_from = None;
        let Some(travel) = self.motion.swipe.finish(cancelled) else {
            return false;
        };
        self.shell
            .update(cx, |shell, cx| shell.set_space_swiping(&self.id, false, cx));
        if let Some(drag) = self.motion.library.finish()
            && drag.owns(travel)
        {
            self.motion.pager.release_at(sample, now(), true);
            let open = crate::library::sidebar_section(&self.id, cx).is_some();
            if drag.commits(travel, cancelled)
                && open == drag.from_library
                && (open || self.library_edge(cx))
            {
                if open {
                    crate::library::close_sidebar(&self.id, cx);
                    crate::diagnostics::hit("library_swipes_closed");
                } else {
                    crate::library::show_sidebar(
                        &self.id,
                        bay_runtime::library::Section::Media,
                        cx,
                    );
                    crate::diagnostics::hit("library_swipes_opened");
                }
                if drag.short_swipe(travel) {
                    crate::diagnostics::hit("library_short_swipes");
                }
            }
            return true;
        }
        let previous = self.motion.pager.selected;
        self.motion.pager.release_at(sample, now(), cancelled);
        if !cancelled && previous != self.motion.pager.selected {
            self.page_to(self.motion.pager.selected, "swipe", cx);
        }
        true
    }

    pub fn cancel_swipe(&mut self, cx: &mut gpui::Context<Self>) {
        if self.finish_swipe(now(), true, cx) {
            crate::diagnostics::hit("space_swipes_recovered");
            cx.notify();
        }
    }

    pub fn continue_swipe(&mut self, event: &gpui::ScrollEvent, cx: &mut gpui::Context<Self>) {
        use gpui::ScrollPhase;
        if matches!(
            event.gesture_phase,
            ScrollPhase::MayBegin | ScrollPhase::Began
        ) {
            self.motion.initial_scroll = self.sidebar.scroll.offset();
        }
        if matches!(self.motion.swipe, Swipe::Idle) {
            return;
        }
        if matches!(self.motion.swipe, Swipe::Coasting)
            && self.motion.paused_from.is_some()
            && event.gesture_phase == ScrollPhase::Changed
        {
            self.motion.swipe.begin(0., 0.);
        }
        if matches!(self.motion.swipe, Swipe::Coasting) {
            if event.gesture_phase == ScrollPhase::Stationary {
                return;
            }
            self.motion.paused_from = None;
            if event.gesture_phase == ScrollPhase::None && event.momentum_phase != ScrollPhase::None
            {
                cx.stop_propagation();
            }
            if !event.momentum_phase.is_active() {
                self.motion.swipe = Swipe::Idle;
            }
            return;
        }
        let phase = match event.gesture_phase {
            ScrollPhase::MayBegin | ScrollPhase::Began => return self.cancel_swipe(cx),
            // Momentum must not add distance. Its arrival also implies fingers
            // lifted if the platform didn't deliver a separate end.
            ScrollPhase::None if event.momentum_phase != ScrollPhase::None => ScrollPhase::Ended,
            other => other,
        };
        match phase {
            ScrollPhase::Changed | ScrollPhase::Stationary => {
                if !self.track_swipe(event, cx) {
                    return;
                }
            }
            ScrollPhase::Ended | ScrollPhase::Cancelled => {
                let cancelled = phase == ScrollPhase::Cancelled;
                if !self.finish_swipe(sample_time(event), cancelled, cx) {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Keep the gesture target still while the space pages move underneath it.
    pub fn sidebar_swipe_area(
        &self,
        slide: gpui::AnyElement,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        use gpui::{InteractiveElement, IntoElement, ParentElement, Styled, div};
        div()
            .id("sidebar-swipe")
            .size_full()
            .on_scroll(cx.listener(|this, event, _, cx| this.swipe(event, cx)))
            .child(slide)
            .into_any_element()
    }

    /// Selects a footer icon with the same pager spring used by the trackpad.
    pub fn pager_select(&mut self, target: usize, cx: &mut gpui::Context<Self>) {
        // With one window per space, this one keeps its page and the space's own comes forward.
        if !self.shell.read(cx).store.one_window_per_space() {
            self.motion.pager.step_to(target, now());
        }
        self.page_to(target, "sidebar", cx);
        cx.notify();
    }

    /// A wheel's step between spaces: the pages settle on the next one, which the window then shows.
    pub fn pager_step(&mut self, delta: isize, cx: &mut gpui::Context<Self>) {
        self.sync_pager(cx);
        let Some((at, count)) = space_index(&self.shell.read(cx).store, &self.id) else {
            return;
        };
        let target = (at as isize + delta).clamp(0, count as isize - 1) as usize;
        if target == at {
            return;
        }
        self.motion.pager.step_to(target, now());
        self.page_to(target, "sidebar", cx);
        cx.notify();
    }

    fn page_to(&mut self, index: usize, source: &'static str, cx: &mut gpui::Context<Self>) {
        let w = self.id.clone();
        crate::app::update_store(&self.shell, cx, |b| {
            let space = b.space_order.get(index).cloned();
            if let Some(space) =
                space.filter(|s| b.windows.get(&w).is_some_and(|w| w.space_id != *s))
            {
                crate::feature_metrics::switch(b, source, &w, &space);
            }
        });
    }
}

impl crate::window::BrowserWindow {
    /// A new live transfer in the focused window flies to the Library button. If the button is hidden or the
    /// user prefers reduced motion, a toast offers to reveal the transfer.
    fn watch_downloads(&mut self, cx: &mut gpui::App) {
        let shell = self.shell.read(cx);
        let b = &shell.store;
        let Some(window) = b.windows.get(&self.id) else {
            return;
        };
        let visible = |d: &bay_state::model::Download| {
            (d.state == "downloading" || bay_runtime::downloads::is_finished(d))
                && bay_state::store::download_visible_in(d, Some(window))
        };
        if let Some(flight) = &self.motion.flight
            && !b.downloads.iter().any(|d| d.id == flight.id && visible(d))
        {
            self.motion.flight = None;
        }
        let Some(id) = b
            .window_ui
            .get(&self.id)
            .and_then(|ui| ui.download_cue.as_ref())
        else {
            return;
        };
        if self.motion.seen.as_ref() == Some(id) {
            return;
        }
        self.motion.seen = Some(id.clone());
        let Some(d) = b.downloads.iter().find(|d| d.id == *id && visible(d)) else {
            return;
        };
        if b.ui.focused_window_id.as_deref() != Some(self.id.as_str()) {
            return;
        }
        let hidden = !window.sidebar_open
            || window.is_small()
            || crate::library::sidebar_section(&self.id, cx).is_some()
            || b.active_tab_id(&self.id, None)
                .is_some_and(|id| shell.pages_fullscreen(&id));
        let status = if bay_runtime::downloads::is_finished(d) {
            "Download complete"
        } else {
            "Download started"
        };
        if !window.incognito {
            crate::telemetry::record(
                "browser_action",
                serde_json::json!({"action":"download_cue"}),
            );
        }
        let still = cx.reduce_motion();
        self.motion.flight = (!hidden).then(|| {
            if !window.incognito {
                crate::diagnostics::hit("download_flights");
            }
            // With reduced motion, just light the button and announce the transfer in the toast.
            let skipped = if still {
                bay_runtime::motion::DOWNLOAD_ARRIVAL_SECONDS
            } else {
                0.
            };
            Flight {
                id: d.id.clone(),
                path: if d.path.is_empty() {
                    d.filename.clone()
                } else {
                    d.path.clone()
                },
                status: status.to_owned(),
                at: now() - skipped,
                still,
            }
        });
        if hidden || still {
            let id = d.id.clone();
            let shell = self.shell.clone();
            let window_id = self.id.clone();
            let toast = crate::toast::Toast::new("arrow.down.circle", status).action(
                "Downloads",
                move |cx| {
                    crate::app::update_store(&shell, cx, |b| b.reveal_download(&window_id, &id));
                },
            );
            crate::toast::show(cx, &self.id, toast);
        }
    }

    /// How big the Library button's glyph is as it catches the download (1 when it isn't).
    pub fn library_bounce(&self) -> f32 {
        self.motion
            .flight
            .as_ref()
            .filter(|f| !f.still)
            .and_then(|f| {
                bay_runtime::motion::download_landing(
                    now() - f.at - bay_runtime::motion::DOWNLOAD_ARRIVAL_SECONDS,
                )
            })
            .map_or(1., |l| l.glyph_scale as f32)
    }

    /// The download on its way: the file's icon pops up over the page and swoops into the sidebar's Library button
    /// (the strip's downloads button with top tabs), which then glows and throws sparks. `sidebar` is its width
    /// shown, 0 hidden.
    pub fn download_flight(
        &self,
        size: gpui::Size<gpui::Pixels>,
        sidebar: f32,
        right: bool,
        top_strip: bool,
        theme: &bay_theme::Theme,
    ) -> Option<gpui::AnyElement> {
        use bay_runtime::motion::{DOWNLOAD_ARRIVAL_SECONDS, download_flight, download_landing};
        use gpui::{
            InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
            div, px,
        };
        const ICON: f64 = 44.;
        const GLYPH: f64 = 16.;
        const FOOTER_BUTTON: f64 = 28.;
        const FOOTER_BOTTOM: f64 = 3. + (41. - 3. - 28.) / 2.;
        let flight = self.motion.flight.as_ref()?;
        let (w, h) = (
            f64::from(f32::from(size.width)),
            f64::from(f32::from(size.height)),
        );
        let sidebar = f64::from(sidebar);
        let sidebar_left = if right { w - sidebar } else { 0. };
        let target = if top_strip {
            (w - 25., 21.)
        } else if sidebar > 0. {
            (
                sidebar_left
                    + f64::from(crate::window::layout::SIDEBAR_INSET + crate::sidebar::LEAD - 6.)
                    + FOOTER_BUTTON / 2.,
                h - FOOTER_BOTTOM - FOOTER_BUTTON / 2.,
            )
        } else {
            return None;
        };
        let start = (
            if right { 0. } else { sidebar } + (w - sidebar) / 2.,
            h * 0.45,
        );
        let elapsed = now() - flight.at;
        let icon = download_flight(elapsed, start, target, GLYPH / ICON).map(|f| {
            let side = (ICON * f.scale) as f32;
            div()
                .absolute()
                .id(gpui::SharedString::from(format!(
                    "download-flight-{}",
                    flight.id
                )))
                .role(gpui::Role::Status)
                .aria_label(gpui::SharedString::from(flight.status.clone()))
                .left(px(f.x as f32 - side / 2.))
                .top(px(f.y as f32 - side / 2.))
                .size(px(side))
                .opacity(f.opacity as f32)
                .child(bay_parts::downloads::file_icon_element(
                    &flight.path,
                    side,
                    bay_widgets::color(&theme.icon),
                ))
                .into_any_element()
        });
        let burst = download_landing(elapsed - DOWNLOAD_ARRIVAL_SECONDS)
            .map(|l| landing_burst(l, target, flight.still, theme));
        if icon.is_none() && burst.is_none() {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .pointer_events_none()
                .children(burst)
                .children(icon)
                .into_any_element(),
        )
    }
}

/// The Library button catching a download at `center`: a soft glow behind it, and sparks thrown up and out in a fan
/// (only the glow with reduced motion).
fn landing_burst(
    landing: bay_runtime::motion::Landing,
    center: (f64, f64),
    still: bool,
    theme: &bay_theme::Theme,
) -> gpui::AnyElement {
    use gpui::{
        IntoElement, LineCap, ParentElement, PathBuilder, PathStyle, StrokeOptions, Styled, canvas,
        div, point, px,
    };
    const BOX: f32 = 64.;
    let accent = bay_widgets::color(&theme.accent);
    let (cx, cy) = (center.0 as f32, center.1 as f32);
    let glow = landing.glow as f32;
    let sparks = if still { None } else { landing.sparks };
    div()
        .absolute()
        .left(px(cx - BOX / 2.))
        .top(px(cy - BOX / 2.))
        .size(px(BOX))
        .child(
            div()
                .absolute()
                .left(px(BOX / 2. - 17.))
                .top(px(BOX / 2. - 17.))
                .size(px(34.))
                .rounded_full()
                .bg(gpui::Rgba {
                    a: accent.a * 0.28 * glow,
                    ..accent
                }),
        )
        .children(sparks.map(|e| {
            let e = e as f32;
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    // Seven rays fanned over the button's top, alternately long and short.
                    let origin = bounds.center();
                    let fade = (1. - e * e).clamp(0., 1.);
                    for i in 0..7 {
                        let angle = (-160. + 140. / 6. * i as f32).to_radians();
                        let long = i % 2 == 0;
                        let inner = 11. + 13. * e;
                        let length = (if long { 7. } else { 4.5 }) * (1. - e) + 0.8;
                        let (dx, dy) = (angle.cos(), angle.sin());
                        let from = origin + point(px(dx * inner), px(dy * inner));
                        let to =
                            origin + point(px(dx * (inner + length)), px(dy * (inner + length)));
                        let width = if long { 1.8 } else { 1.4 };
                        let mut path = PathBuilder::stroke(px(width)).with_style(
                            PathStyle::Stroke(StrokeOptions {
                                line_width: width,
                                line_cap: LineCap::Round,
                                ..Default::default()
                            }),
                        );
                        path.move_to(from);
                        path.line_to(to);
                        if let Ok(path) = path.build() {
                            window.paint_path(
                                path,
                                gpui::Rgba {
                                    a: accent.a * fade,
                                    ..accent
                                },
                            );
                        }
                    }
                },
            )
            .absolute()
            .inset_0()
        }))
        .into_any_element()
}
