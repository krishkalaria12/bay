//! The app's motion: the trackpad's taps, tab tear-off, and what each window animates on its own.

mod tear_off;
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
    /// The spaces two fingers page between (SpaceSwipe.tsx with NNPager).
    pub pager: bay_runtime::motion::Pager,
    /// The width a space's page takes (the sidebar's).
    pub page_width: f32,
    /// A gesture's travel before it's known to go sideways (dx, dy), and once it does.
    pending: Option<(f64, f64)>,
    travel: Option<f64>,
    /// The space the pager last followed: a switch made elsewhere slides there, a reorder doesn't.
    space: Option<String>,
    /// Only the last consumed start, so restoring history and progress ticks stay quiet.
    seen: Option<String>,
    flight: Option<Flight>,
    /// Two fingers taking the open Library back to the first space: their travel before it's known to go sideways,
    /// then how far they've gone (negative: toward the first space).
    library_pending: Option<(f64, f64)>,
    library_travel: Option<f64>,
    /// The fingers' last sideways step over the Library, for a flick.
    library_flick: f64,
    /// The Library sidebar's width, and the section the swipe toward it shows.
    pub library_width: f32,
    pub library_section: Option<bay_runtime::library::Section>,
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
            pager: bay_runtime::motion::Pager::new(0, 1),
            page_width: 250.,
            pending: None,
            travel: None,
            space: None,
            seen: None,
            flight: None,
            library_pending: None,
            library_travel: None,
            library_flick: 0.,
            library_width: 300.,
            library_section: None,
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

/// How far back toward the first space letting go puts the Library away, as a share of its width, and the last step
/// (points) that counts as a flick.
const LIBRARY_BACK_THRESHOLD: f64 = 0.33;
const LIBRARY_FLICK: f64 = 12.;

/// How far fingers `travel` points sideways push the Library `width` wide back, in points: at the pager's half speed,
/// with a rubber band past its width.
fn library_pushed(travel: f64, width: f64) -> f64 {
    bay_runtime::motion::rubber_band((-travel * 0.5).max(0.), width, 60., 0.55)
}

/// The window's space and the spaces in order, for its pager (none in a private window).
fn space_index(b: &bay_state::Browser, window_id: &str) -> Option<(usize, usize)> {
    let w = b.windows.get(window_id).filter(|w| !w.incognito)?;
    let at = b.space_order.iter().position(|id| *id == w.space_id)?;
    Some((at, b.space_order.len()))
}

impl crate::window::BrowserWindow {
    /// Anything in the window still moving: it keeps asking for frames until it lands.
    pub fn animating(&mut self, cx: &mut gpui::App) -> bool {
        crate::live::motion::reduce_motion(cx.reduce_motion());
        let now = now();
        if self.motion.pager.moving() && !self.motion.pager.tracking() {
            self.motion.pager.frame(now);
        }
        self.watch_downloads(cx);
        if self.motion.flight.as_ref().is_some_and(|flight| {
            (cx.reduce_motion() && !flight.still)
                || now - flight.at > bay_runtime::motion::DOWNLOAD_FLIGHT_SECONDS
        }) {
            self.motion.flight = None;
        }
        let shell = self.shell.read(cx);
        crate::tab_strip::moving(&self.id)
            || self.sidebar.rows.moving(now)
            || self.sidebar.badges.moving(now)
            || self.sidebar.spaces.moving(now)
            || crate::little_bay::moving(&self.id)
            || self.motion.pager.moving()
            || self.motion.flight.is_some()
            || crate::live::motion::moving(&self.id)
            || crate::new_tab::motion::moving(&self.id, cx)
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
        let space = &b.space_order[at];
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

    /// Two fingers on the trackpad over the sidebar or strip (SpaceSwipeArea): once they go sideways the spaces follow
    /// them, a tick at each space passed, and letting go settles on the nearest or the flicked-to one. True when the
    /// event was the pager's (a wheel without phases is left to the caller).
    pub fn pager_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        use gpui::ScrollPhase;
        // A trackpad's coasting after the fingers lift outlasts the settle: left to the wheel's steps, it paged on
        // past the space a swipe had just landed on.
        if event.momentum_phase != ScrollPhase::None {
            return true;
        }
        if event.gesture_phase == ScrollPhase::None {
            return false;
        }
        let delta = event.delta.pixel_delta(gpui::px(20.));
        let (dx, dy) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
        let now = now();
        match event.gesture_phase {
            ScrollPhase::MayBegin | ScrollPhase::Began => {
                // New fingers while the last swipe still holds the pages: its end never came, so they go home
                // instead of staying where it left them.
                if self.motion.travel.take().is_some() || self.motion.pager.tracking() {
                    self.motion.pager.release(now, true);
                    crate::diagnostics::hit("space_swipes_recovered");
                    cx.notify();
                }
                self.motion.pending = Some((dx, dy));
            }
            ScrollPhase::Changed | ScrollPhase::Stationary => {
                if let Some(travel) = self.motion.travel.as_mut() {
                    *travel += dx;
                    let travel = *travel;
                    if self.motion.pager.track(travel, now) {
                        haptic("alignment");
                    }
                    cx.notify();
                    return true;
                }
                let Some((px, py)) = self.motion.pending.as_mut() else {
                    return false;
                };
                *px += dx;
                *py += dy;
                let (px, py) = (*px, *py);
                if px.abs() + py.abs() < 4. {
                    return false;
                }
                self.motion.pending = None;
                let lead = self.library_leads(cx);
                let paged = space_index(&self.shell.read(cx).store, &self.id)
                    .is_some_and(|(_, count)| count > 1 || lead);
                if px.abs() <= py.abs() || !paged {
                    return false;
                }
                self.sync_pager(cx);
                self.motion
                    .pager
                    .begin_with_lead(f64::from(self.motion.page_width), lead);
                self.motion.travel = Some(px);
                if self.motion.pager.track(px, now) {
                    haptic("alignment");
                }
                cx.notify();
                return true;
            }
            ScrollPhase::Ended | ScrollPhase::Cancelled => {
                self.motion.pending = None;
                if self.motion.travel.take().is_none() {
                    return false;
                }
                let pushed =
                    (self.motion.pager.lead_reveal() * f64::from(self.motion.page_width)) as f32;
                if self
                    .motion
                    .pager
                    .release(now, event.gesture_phase == ScrollPhase::Cancelled)
                {
                    self.open_library_by_swipe(pushed, cx);
                } else {
                    self.page_to(self.motion.pager.selected, "swipe", cx);
                }
                cx.notify();
                return true;
            }
            ScrollPhase::None => {}
        }
        self.motion.travel.is_some()
    }

    /// Whether a swipe past the first space pages to the Library, as Arc has it: where it would open in the sidebar.
    fn library_leads(&self, cx: &gpui::App) -> bool {
        let b = &self.shell.read(cx).store;
        bay_runtime::library::lists::public_window(b, &self.id)
            && bay_runtime::library::lists::fits_sidebar(b, &self.id)
            && crate::library::sidebar_section(&self.id, cx).is_none()
    }

    /// The fingers let go on the Library's page: it opens at the section it last showed, carried on from where they
    /// left it.
    fn open_library_by_swipe(&mut self, pushed: f32, cx: &mut gpui::Context<Self>) {
        let section = crate::library::sidebar_section(&self.id, cx)
            .or(self.motion.library_section)
            .unwrap_or(bay_runtime::library::Section::Media);
        haptic("levelChange");
        self.motion.library.swiped(pushed);
        crate::library::show_sidebar(&self.id, section, cx);
        crate::diagnostics::hit("library_swiped");
        cx.notify();
    }

    /// Two fingers over the open Library (Arc's): once they go sideways toward the first space it follows them, and
    /// letting go past a third of the way, or with a flick, puts it away for the tabs. True when the event was theirs.
    pub fn library_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        use gpui::ScrollPhase;
        if event.momentum_phase != ScrollPhase::None {
            return self.motion.library_travel.is_some();
        }
        let delta = event.delta.pixel_delta(gpui::px(20.));
        let (dx, dy) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
        match event.gesture_phase {
            ScrollPhase::MayBegin | ScrollPhase::Began => {
                self.motion.library_pending = Some((dx, dy));
                self.motion.library_travel = None;
                false
            }
            ScrollPhase::Changed | ScrollPhase::Stationary => {
                let width = f64::from(self.motion.library_width);
                if let Some(travel) = self.motion.library_travel.as_mut() {
                    let before = library_pushed(*travel, width);
                    *travel += dx;
                    let after = library_pushed(*travel, width);
                    let past = |p: f64| p >= LIBRARY_BACK_THRESHOLD * width;
                    if past(before) != past(after) {
                        haptic("alignment");
                    }
                    self.motion.library_flick = dx;
                    cx.notify();
                    return true;
                }
                let Some((px, py)) = self.motion.library_pending.as_mut() else {
                    return false;
                };
                *px += dx;
                *py += dy;
                let (px, py) = (*px, *py);
                if px.abs() + py.abs() < 4. {
                    return false;
                }
                self.motion.library_pending = None;
                // Only toward the first space: the other way there's nothing to page to.
                if px.abs() <= py.abs() || px >= 0. {
                    return false;
                }
                self.motion.library_travel = Some(px);
                cx.notify();
                true
            }
            ScrollPhase::Ended | ScrollPhase::Cancelled => {
                self.motion.library_pending = None;
                let Some(travel) = self.motion.library_travel.take() else {
                    return false;
                };
                let flick = std::mem::take(&mut self.motion.library_flick);
                let width = f64::from(self.motion.library_width);
                let pushed = library_pushed(travel, width);
                let away = event.gesture_phase == ScrollPhase::Ended
                    && (pushed >= LIBRARY_BACK_THRESHOLD * width || flick < -LIBRARY_FLICK);
                if away {
                    self.motion.library.swiped((width - pushed).max(0.) as f32);
                    haptic("levelChange");
                    crate::library::close_sidebar(&self.id, cx);
                }
                cx.notify();
                true
            }
            ScrollPhase::None => false,
        }
    }

    /// The sidebar's slot, taking two fingers between spaces and to and from the Library. It holds still while the
    /// pages move: a swipe toward the Library slides the tabs out from under the pointer, and a listener on them
    /// stopped hearing the fingers there, leaving the pages stuck halfway.
    pub fn sidebar_swipe_area(
        &self,
        slide: gpui::AnyElement,
        open: bool,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        use gpui::{InteractiveElement, IntoElement, ParentElement, Styled, div};
        let library = open || self.motion.library_travel.is_some();
        div()
            .id("sidebar-swipe")
            .size_full()
            .on_scroll(cx.listener(move |this, event: &gpui::ScrollEvent, _, cx| {
                if !library {
                    this.swipe(event, cx);
                    return;
                }
                if this.library_scroll(event, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(slide)
            .into_any_element()
    }

    /// How far fingers are pushing the open Library back toward the first space, in points.
    pub fn library_back(&self) -> Option<f32> {
        let width = f64::from(self.motion.library_width);
        self.motion
            .library_travel
            .map(|t| library_pushed(t, width) as f32)
    }

    /// Selects a footer icon with the same pager spring used by the trackpad.
    pub fn pager_select(&mut self, target: usize, cx: &mut gpui::Context<Self>) {
        self.motion.pager.step_to(target, now());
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
                sidebar_left + f64::from(crate::window::layout::SIDEBAR_INSET) + FOOTER_BUTTON / 2.,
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
                .child(crate::pages::downloads::file_icon_element(
                    &flight.path,
                    side,
                    theme,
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
