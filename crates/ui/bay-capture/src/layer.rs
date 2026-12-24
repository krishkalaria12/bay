//! A tab's capture over its page, once taken (CaptureLayer.tsx CaptureResult): the page shaded, the picture lifted from
//! where it was taken to where it fits, and its bar of actions under it (above it at the pane's foot). Esc or a click
//! on the shade puts it away; ↩ and ⌘C copy it. Mark Up takes the pane while it's open (markup.rs).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use bay_runtime::capture::session::{Phase, Session};
use bay_runtime::capture::{
    CAPTURE_BAR_HEIGHT, COMPACT_BAR_BELOW, SIZE_HIDDEN_BELOW, bar_left, place_capture, source_box,
};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight,
    KeyDownEvent, Pixels, Role, SharedString, Stateful, TextRun, Window, div, img, prelude::*, px,
};

use super::Host;
use super::markup::Editor;

/// A button in the bar: its symbol, title, tooltip and what it does.
struct BarButton {
    id: &'static str,
    icon: &'static str,
    title: &'static str,
    tooltip: &'static str,
    run: fn(&Host, &str, &mut App),
}

const BUTTONS: [BarButton; 7] = [
    BarButton {
        id: "capture-copy",
        icon: "doc.on.doc",
        title: "Copy",
        tooltip: bay_widgets::tokens::hint("Copy (⌘C)", "Copy (Ctrl+C)"),
        run: |host, tab, cx| host.update(cx, |s, cx| super::copy(s, tab, cx)),
    },
    BarButton {
        id: "capture-library",
        icon: "books.vertical",
        title: "Library",
        tooltip: "Save to Library",
        run: |host, tab, cx| super::to_library(host, tab, false, cx),
    },
    BarButton {
        id: "capture-easel",
        icon: "scribble.variable",
        title: "Easel",
        tooltip: "Add to Easel",
        run: |host, tab, cx| super::to_library(host, tab, true, cx),
    },
    BarButton {
        id: "capture-save",
        icon: "arrow.down.circle",
        title: "Save",
        tooltip: "Save to Downloads",
        run: |host, tab, cx| host.update(cx, |s, cx| super::save(s, tab, cx)),
    },
    BarButton {
        id: "capture-share",
        icon: "square.and.arrow.up",
        title: "Share",
        tooltip: "Share",
        run: |host, tab, cx| super::share(host, tab, cx),
    },
    BarButton {
        id: "capture-markup",
        icon: "pencil.tip.crop.circle",
        title: "Mark Up",
        tooltip: "Mark Up",
        run: |_, tab, cx| super::set_markup(tab, true, cx),
    },
    BarButton {
        id: "capture-retake",
        icon: "arrow.counterclockwise",
        title: "Retake",
        tooltip: "Retake",
        run: |host, tab, cx| host.update(cx, |s, cx| super::retake(s, tab, cx)),
    },
];

/// The capture's view for one tab.
pub struct CaptureLayer {
    image: Option<bay_runtime::capture::session::CapturedImage>,
    host: Host,
    tab_id: String,
    /// The pane's size under its toolbar, in points.
    pane: (f64, f64),
    focus: FocusHandle,
    /// The picture last given the keyboard, so each new one takes it once.
    focused: Option<String>,
    editor: Option<Entity<Editor>>,
    /// The bar's width as last laid out (onLayout), to centre it under the picture.
    measured: Rc<Cell<f32>>,
    controls: super::probe::Controls,
}

impl CaptureLayer {
    pub(super) fn describe_controls(&self) -> serde_json::Value {
        self.controls.describe()
    }

    pub(super) fn describe_editor(&self, cx: &App) -> Option<serde_json::Value> {
        self.editor.as_ref().map(|e| e.read(cx).describe())
    }

    pub(super) fn dev_editor(&self, args: &serde_json::Value, cx: &mut App) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, cx| e.dev(args, cx));
        }
    }
}

/// The capture over a tab's pane (`pane`: its page's size), once it's taken.
pub fn layer(
    host: impl FnOnce() -> Host,
    tab_id: &str,
    pane: (f64, f64),
    cx: &mut App,
) -> Option<AnyElement> {
    if !super::session(tab_id, cx).is_some_and(|s| s.is_ready()) {
        if let Some(s) = cx.try_global::<super::CaptureState>()
            && s.layers.contains_key(tab_id)
        {
            super::state(cx).layers.remove(tab_id);
        }
        return None;
    }
    let entity = match super::state(cx).layers.get(tab_id).cloned() {
        Some(entity) => entity,
        None => {
            let (host, tab) = (host(), tab_id.to_owned());
            let entity = cx.new(|cx| CaptureLayer {
                image: None,
                host,
                tab_id: tab,
                pane,
                focus: cx.focus_handle(),
                focused: None,
                measured: Rc::new(Cell::new(0.)),
                controls: super::probe::Controls::default(),
                editor: None,
            });
            super::state(cx)
                .layers
                .insert(tab_id.to_owned(), entity.clone());
            entity
        }
    };
    entity.update(cx, |layer, cx| {
        if layer.pane != pane {
            layer.pane = pane;
            cx.notify();
        }
    });
    Some(div().absolute().inset_0().child(entity).into_any_element())
}

fn text_width(window: &mut Window, text: &str, size: f32, weight: FontWeight) -> f32 {
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let width: Pixels = window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
        .width;
    f32::from(width)
}

fn bar_button(theme: &Theme, b: &BarButton, compact: bool) -> Stateful<Div> {
    div()
        .id(b.id)
        .h(px(30.))
        .px(px(9.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(8.))
        .role(Role::Button)
        .aria_label(b.title)
        .hover(|s| s.bg(color(&theme.toolbar_hover)))
        .active(|s| s.bg(color(&theme.toolbar_pressed)))
        .tooltip(bay_widgets::tooltip(b.tooltip))
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(b.icon).size(13.).color(color(&theme.icon))),
        )
        .when(!compact, |d| {
            d.child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color(&theme.text_primary))
                    .child(b.title),
            )
        })
}

impl CaptureLayer {
    fn theme(&self, window: &Window, cx: &App) -> Theme {
        let dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let b = self.host.store(cx);
        let tab = b.tabs.get(&self.tab_id);
        bay_theme::theme_for(&bay_theme::theme_key(
            b,
            tab.map(|t| t.window_id.as_str()),
            None,
            &bay_theme::LookInputs {
                contrast: bay_platform::a11y::increase_contrast(),
                app_dark: dark,
                ..Default::default()
            },
        ))
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let (host, tab) = (self.host.clone(), self.tab_id.clone());
        match k.key.as_str() {
            "escape" => host.update(cx, |s, cx| super::close(s, &tab, cx)),
            "enter" if !k.modifiers.platform => host.update(cx, |s, cx| super::copy(s, &tab, cx)),
            "c" if k.modifiers.platform && !k.modifiers.shift => {
                host.update(cx, |s, cx| super::copy(s, &tab, cx))
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn result(
        &mut self,
        session: &Session,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(image) = session.image.clone() else {
            return div().into_any_element();
        };
        if self.focused.as_deref() != Some(image.path.as_str()) {
            self.focused = Some(image.path.clone());
            window.focus(&self.focus, cx);
        }
        let pane = self.pane;
        let from = source_box(session.area.as_ref(), &image, pane);
        let placed = place_capture(from, pane);
        let to = placed.image;
        let compact = pane.0 < COMPACT_BAR_BELOW;
        let show_size = pane.0 >= SIZE_HIDDEN_BELOW;
        let size_text = format!("{} × {}", image.width as i64, image.height as i64);

        // The bar's width, from its contents, to centre it under the picture.
        let titles: f32 = if compact {
            0.
        } else {
            BUTTONS
                .iter()
                .map(|b| 6. + text_width(window, b.title, 12.5, FontWeight::MEDIUM))
                .sum()
        };
        let size_width = if show_size {
            text_width(window, &size_text, 11., FontWeight::NORMAL) + 8.
        } else {
            0.
        };
        let buttons = BUTTONS.len() as f32;
        let estimate = 8. + buttons * 34. + titles + (buttons + 2.) * 2. + 8.5 + size_width + 28.;
        let bar_width = match self.measured.get() {
            w if w > 0. => w,
            _ => estimate,
        };
        let left = bar_left(to, f64::from(bar_width), pane.0);

        let shade = if theme.dark {
            gpui::hsla(0., 0., 0., 0.45)
        } else {
            gpui::hsla(0., 0., 0., 0.3)
        };
        let lift = Animation::new(Duration::from_millis(900)).with_easing(lift_easing);
        let key = SharedString::from(format!("capture-lift:{}", image.path));
        let shade_click = (self.host.clone(), self.tab_id.clone());
        let picture = div()
            .id("capture-picture")
            .absolute()
            .rounded(px(6.))
            .bg(gpui::white())
            .overflow_hidden()
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.35),
                offset: gpui::point(px(0.), px(10.)),
                blur_radius: px(22.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .role(Role::Image)
            .aria_label(SharedString::from(session.name.clone()))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(6.))
                    .border(px(1.))
                    .border_color(gpui::hsla(0., 0., 1., 0.7)),
            )
            .when_some(
                super::draggable_capture(&self.host, &self.tab_id, cx),
                |picture, state| {
                    bay_library::library::draggable_image(
                        picture,
                        bay_library::library::ImageDrag::Capture {
                            tab: self.tab_id.clone(),
                            generation: state.captures.generation(&self.tab_id),
                            path: image.path.clone(),
                        },
                        PathBuf::from(&image.path),
                    )
                },
            )
            .child(img(PathBuf::from(&image.path)).size_full())
            .with_animation(key.clone(), lift.clone(), move |p, t| {
                bay_widgets::motion_probe::sample("capture-picture", t);
                let at = |a: f64, b: f64| px((a + (b - a) * f64::from(t)) as f32);
                p.left(at(from.x, to.x))
                    .top(at(from.y, to.y))
                    .w(at(from.width, to.width))
                    .h(at(from.height, to.height))
            });

        let separator = if theme.dark {
            gpui::hsla(0., 0., 1., 0.16)
        } else {
            gpui::hsla(0., 0., 0., 0.12)
        };
        let (fill, edge) = if theme.dark {
            ("rgba(38,36,37,0.97)", "rgba(255,255,255,0.14)")
        } else {
            ("rgba(252,251,252,0.98)", "rgba(0,0,0,0.12)")
        };
        let mut row = div()
            .id("capture-bar")
            .relative()
            .h(px(CAPTURE_BAR_HEIGHT as f32))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(2.))
            .rounded(px(12.))
            .bg(color(fill))
            .border(px(0.5))
            .border_color(color(edge))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., if theme.dark { 0.45 } else { 0.18 }),
                offset: gpui::point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .role(Role::Toolbar)
            .aria_label("Capture");
        for b in BUTTONS.iter().filter(|b| match b.id {
            "capture-share" => bay_platform::capabilities::CURRENT.share_sheet,
            "capture-markup" => bay_platform::capabilities::CURRENT.capture_rendering,
            _ => true,
        }) {
            let (host, tab, run) = (self.host.clone(), self.tab_id.clone(), b.run);
            row = row.child(
                self.controls
                    .track(b.id, bar_button(theme, b, compact))
                    .on_click(move |_, _, cx| run(&host, &tab, cx)),
            );
        }
        let close = (self.host.clone(), self.tab_id.clone());
        row = row
            .child(div().w(px(0.5)).h(px(20.)).mx(px(4.)).bg(separator))
            .when(show_size, |r| {
                r.child(
                    div()
                        .mx(px(4.))
                        .text_size(px(11.))
                        .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                            "tnum".into(),
                            1,
                        )])))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(size_text.clone())),
                )
            })
            .child(
                div()
                    .id("capture-close")
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .role(Role::Button)
                    .aria_label("Close")
                    .hover(|s| s.bg(color(&theme.toolbar_hover)))
                    .active(|s| s.bg(color(&theme.toolbar_pressed)))
                    .tooltip(bay_widgets::tooltip("Close (esc)"))
                    .child(Icon::new("xmark").size(12.).color(color(&theme.icon)))
                    .on_click(move |_, _, cx| {
                        let (host, tab) = close.clone();
                        host.update(cx, |s, cx| super::close(s, &tab, cx));
                    }),
            );
        let above = placed.bar_above;
        let bar = div()
            .absolute()
            .top(px(placed.bar_top as f32))
            .left(px(left as f32))
            .child(row.child(measure(self.measured.clone(), cx.entity().downgrade())))
            .with_animation(
                SharedString::from(format!("capture-bar:{}", image.path)),
                lift.clone(),
                move |bar, t| {
                    bay_widgets::motion_probe::sample("capture-bar", t);
                    bar.opacity((t * 1.4).clamp(0., 1.))
                        .mt(px(if above { 6. } else { -6. } * (1. - t)))
                },
            );

        div()
            .id("capture-result")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .key_context("CaptureLayer")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key_down(event, cx)))
            .child(
                div()
                    .id("capture-shade")
                    .absolute()
                    .inset_0()
                    .bg(shade)
                    .occlude()
                    .on_click(move |_, _, cx| {
                        let (host, tab) = shade_click.clone();
                        host.update(cx, |s, cx| super::close(s, &tab, cx));
                    })
                    .with_animation(
                        SharedString::from(format!("capture-shade:{}", image.path)),
                        lift,
                        |shade, t| {
                            bay_widgets::motion_probe::sample("capture-shade", t);
                            shade.opacity(t.clamp(0., 1.))
                        },
                    ),
            )
            .child(picture)
            .child(bar)
            .into_any_element()
    }
}

/// Keeps the bar's laid-out width, drawing again when it changed.
fn measure(measured: Rc<Cell<f32>>, layer: gpui::WeakEntity<CaptureLayer>) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, cx| {
            let width = f32::from(bounds.size.width);
            if (width - measured.get()).abs() > 0.5 {
                measured.set(width);
                cx.defer(move |cx| {
                    let _ = layer.update(cx, |_, cx| cx.notify());
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// The lift's spring, as bouncySpring(14, 4): out quickly, a little past, and back.
fn lift_easing(t: f32) -> f32 {
    bay_runtime::motion::Spring::bouncy(14., 4.).progress(f64::from(t) * 0.9) as f32
}

impl Render for CaptureLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(session) = super::session(&self.tab_id, cx).filter(|s| s.is_ready()) else {
            return div().into_any_element();
        };
        self.image = session.image.clone();
        let theme = self.theme(window, cx);
        if session.phase == Phase::Markup {
            let editor = match self.editor.clone() {
                Some(editor) => editor,
                None => {
                    let image = session.image.clone().unwrap_or_else(|| {
                        bay_runtime::capture::session::CapturedImage::new(String::new(), 1., 1.)
                    });
                    let editor = cx.new(|cx| Editor::new(self.tab_id.clone(), image, cx));
                    self.editor = Some(editor.clone());
                    editor
                }
            };
            editor.update(cx, |e, cx| e.set_pane(self.pane, theme.clone(), cx));
            return div().absolute().inset_0().child(editor).into_any_element();
        }
        if self.editor.take().is_some() {
            self.focused = None;
        }
        self.result(&session, &theme, window, cx)
    }
}
