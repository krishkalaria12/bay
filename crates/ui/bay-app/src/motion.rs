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
    /// The downloads already seen, and the newest one's flight.
    seen: Option<std::collections::HashSet<String>>,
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
    path: String,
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
        if self
            .motion
            .flight
            .as_ref()
            .is_some_and(|f| now - f.at > bay_runtime::motion::DOWNLOAD_FLIGHT_SECONDS)
        {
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
                self.motion.pending = Some((dx, dy));
                self.motion.travel = None;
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
                let paged = space_index(&self.shell.read(cx).store, &self.id)
                    .is_some_and(|(_, count)| count > 1);
                if px.abs() <= py.abs() || !paged {
                    return false;
                }
                self.sync_pager(cx);
                self.motion.pager.begin(f64::from(self.motion.page_width));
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
                self.motion
                    .pager
                    .release(now, event.gesture_phase == ScrollPhase::Cancelled);
                self.page_to(self.motion.pager.selected, "swipe", cx);
                cx.notify();
                return true;
            }
            ScrollPhase::None => {}
        }
        self.motion.travel.is_some()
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
    /// A download that has just started in the focused window flies to the Library button (Arc's catch); a second
    /// within the flight starts it again. Not while the Library itself fills the sidebar: the button isn't there.
    fn watch_downloads(&mut self, cx: &gpui::App) {
        let b = &self.shell.read(cx).store;
        let seen = self
            .motion
            .seen
            .get_or_insert_with(|| b.downloads.iter().map(|d| d.id.clone()).collect());
        let fresh = b.downloads.iter().find(|d| !seen.contains(&d.id)).cloned();
        seen.extend(b.downloads.iter().map(|d| d.id.clone()));
        let Some(d) = fresh else {
            return;
        };
        let focused = b.ui.focused_window_id.as_deref() == Some(self.id.as_str());
        if !focused
            || !bay_state::store::download_visible_in(&d, b.windows.get(&self.id))
            || crate::library::sidebar_section(&self.id, cx).is_some()
        {
            return;
        }
        let path = if d.path.is_empty() {
            d.filename
        } else {
            d.path
        };
        // With reduced motion the icon doesn't fly: only the landing plays.
        let still = cx.reduce_motion();
        let skipped = if still {
            bay_runtime::motion::DOWNLOAD_ARRIVAL_SECONDS
        } else {
            0.
        };
        let at = now() - skipped;
        self.motion.flight = Some(Flight { path, at, still });
        crate::diagnostics::hit("download_flights");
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
    /// (the strip's downloads button with top tabs, the window's corner with the sidebar hidden), which then glows and
    /// throws sparks. `sidebar` is its width shown, 0 hidden.
    pub fn download_flight(
        &self,
        size: gpui::Size<gpui::Pixels>,
        sidebar: f32,
        right: bool,
        top_strip: bool,
        theme: &bay_theme::Theme,
    ) -> Option<gpui::AnyElement> {
        use bay_runtime::motion::{DOWNLOAD_ARRIVAL_SECONDS, download_flight, download_landing};
        use gpui::{IntoElement, ParentElement, Styled, div, px};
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
        let (target, catches) = if top_strip {
            ((w - 25., 21.), true)
        } else if sidebar > 0. {
            (
                (
                    sidebar_left
                        + f64::from(crate::window::layout::SIDEBAR_INSET)
                        + FOOTER_BUTTON / 2.,
                    h - FOOTER_BOTTOM - FOOTER_BUTTON / 2.,
                ),
                true,
            )
        } else {
            ((24., 24.), false)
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
        let burst = catches
            .then(|| download_landing(elapsed - DOWNLOAD_ARRIVAL_SECONDS))
            .flatten()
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
