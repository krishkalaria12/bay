//! A tab's capture over its page, once taken (CaptureLayer.tsx CaptureResult): the page shaded, the picture lifted from
//! where it was taken to where it fits, and its bar of actions under it (above it at the pane's foot). Esc or a click
//! on the shade puts it away; ↩ and ⌘C copy it. Mark Up takes the pane while it's open (markup.rs).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use bay_parts::drawing::divider;
use bay_runtime::capture::session::{Phase, Session};
use bay_runtime::capture::{
    CAPTURE_BAR_HEIGHT, COMPACT_BAR_BELOW, SIZE_HIDDEN_BELOW, bar_left, place_capture, source_box,
};
use bay_theme::Theme;
use bay_theme::design::{Depth, Roles, TextRole, corner, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::ui::{Button, ButtonKind, IconButton, Surface, shadow, solid_look, text};
use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, Role,
    SharedString, SpringAnimation, SpringConfig, Window, div, img, prelude::*, px,
};

use super::Host;
use super::markup::Editor;

/// How dark the page gets under the picture, in light and in dark.
const SHADE: [f32; 2] = [0.3, 0.45];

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
    /// The bar's width as last laid out, to center it under the picture.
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

/// A button of the bar, its symbol alone where the pane is narrow.
fn bar_button(
    b: &BarButton,
    compact: bool,
    roles: &Roles,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    if compact {
        return IconButton::new(b.id, b.icon, b.tooltip, roles)
            .on_click(click)
            .into_any_element();
    }
    Button::new(b.id, b.title, roles)
        .kind(ButtonKind::Plain)
        .icon(b.icon)
        .tip(b.tooltip)
        .on_click(click)
        .into_any_element()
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

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let command = k.modifiers.secondary(cx);
        let (host, tab) = (self.host.clone(), self.tab_id.clone());
        match k.key.as_str() {
            "escape" => host.update(cx, |s, cx| super::close(s, &tab, cx)),
            // Return on one of the bar's buttons is that button's.
            "enter" if !command && self.focus.is_focused(window) => {
                host.update(cx, |s, cx| super::copy(s, &tab, cx))
            }
            "c" if command && !k.modifiers.shift => {
                host.update(cx, |s, cx| super::copy(s, &tab, cx))
            }
            "tab" if !k.modifiers.platform && !k.modifiers.control && !k.modifiers.alt => {
                window.focus_next_in(&self.focus, k.modifiers.shift, cx)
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
        let size = format!("{} × {}", image.width as i64, image.height as i64);
        let bar_width = self.measured.get();
        let left = bar_left(to, f64::from(bar_width), pane.0);

        let look = solid_look(SurfaceRole::Popover, theme);
        let r = &look.roles;
        let key = SharedString::from(format!("capture-lift:{}", image.path));
        let shade_click = (self.host.clone(), self.tab_id.clone());
        let picture = div()
            .id("capture-picture")
            .absolute()
            .rounded(px(corner::SMALL))
            .bg(gpui::white())
            .overflow_hidden()
            .shadow(shadow(Depth::Modal, theme.dark))
            .occlude()
            .role(Role::Image)
            .aria_label(SharedString::from(session.name.clone()))
            .when_some(
                super::draggable_capture(&self.host, &self.tab_id, cx),
                |picture, state| {
                    bay_parts::image_drag::draggable_image(
                        picture,
                        bay_parts::image_drag::ImageDrag::Capture {
                            tab: self.tab_id.clone(),
                            generation: state.captures.generation(&self.tab_id),
                            path: image.path.clone(),
                        },
                        PathBuf::from(&image.path),
                    )
                },
            )
            .child(img(PathBuf::from(&image.path)).size_full())
            .with_spring(key, lift(), move |p, t| {
                bay_widgets::motion_probe::sample("capture-picture", t);
                let at = |a: f64, b: f64| px((a + (b - a) * f64::from(t)) as f32);
                p.left(at(from.x, to.x))
                    .top(at(from.y, to.y))
                    .w(at(from.width, to.width))
                    .h(at(from.height, to.height))
            });

        let mut row = div()
            .id("capture-bar")
            .relative()
            .h(px(CAPTURE_BAR_HEIGHT as f32))
            .px(px(space::TIGHT))
            .flex()
            .items_center()
            .gap(px(space::HAIR))
            .role(Role::Toolbar)
            .aria_label("Capture");
        for b in BUTTONS.iter().filter(|b| match b.id {
            "capture-share" => bay_platform::capabilities::CURRENT.share_sheet,
            "capture-markup" => bay_platform::capabilities::CURRENT.capture_rendering,
            _ => true,
        }) {
            let (host, tab, run) = (self.host.clone(), self.tab_id.clone(), b.run);
            let focus = self.focus.clone();
            let click = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                // The mouse leaves the keyboard on the capture, so Return still copies it.
                if !event.is_keyboard() {
                    window.focus(&focus, cx);
                }
                run(&host, &tab, cx);
            };
            row = row.child(self.controls.track(b.id, bar_button(b, compact, r, click)));
        }
        let close = (self.host.clone(), self.tab_id.clone());
        row = row
            .child(divider(r))
            .when(show_size, |row| {
                row.child(
                    text(TextRole::Support, r.text_second, size)
                        .mx(px(space::TIGHT))
                        .whitespace_nowrap(),
                )
            })
            .child(
                IconButton::new("capture-close", "xmark", "Close (Esc)", r).on_click(
                    move |_, _, cx| {
                        let (host, tab) = close.clone();
                        host.update(cx, |s, cx| super::close(s, &tab, cx));
                    },
                ),
            )
            .child(measure(self.measured.clone(), cx.entity().downgrade()));
        let slide = if placed.bar_above {
            space::LABEL
        } else {
            -space::LABEL
        };
        let bar = div()
            .absolute()
            .top(px(placed.bar_top as f32))
            .left(px(left as f32))
            .child(Surface::new("capture-bar-surface", &look).child(row))
            .with_spring(
                SharedString::from(format!("capture-bar:{}", image.path)),
                lift(),
                move |bar, t| {
                    bay_widgets::motion_probe::sample("capture-bar", t);
                    // It shows once its width, and so its place, is known.
                    let shown = if bar_width > 0. { t * 1.4 } else { 0. };
                    bar.group_opacity(shown.clamp(0., 1.))
                        .mt(px(slide * (1. - t)))
                },
            );
        let [light, dark] = SHADE;
        let shade = gpui::black().opacity(if theme.dark { dark } else { light });

        div()
            .id("capture-result")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .key_context("CaptureLayer")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.key_down(event, window, cx)
            }))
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
                    .with_spring(
                        SharedString::from(format!("capture-shade:{}", image.path)),
                        lift(),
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

/// The lift: out quickly, a little past, and back.
fn lift() -> SpringAnimation<f32> {
    let spring = bay_runtime::motion::Spring::bouncy(14., 4.);
    let config = SpringConfig::new(
        spring.stiffness as f32,
        spring.damping as f32,
        spring.mass as f32,
    );
    SpringAnimation::new(config).to(1.).from(0.)
}

impl Render for CaptureLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(session) = super::session(&self.tab_id, cx).filter(|s| s.is_ready()) else {
            return div().into_any_element();
        };
        self.image = session.image.clone();
        let theme = self.theme(window, cx);
        bay_widgets::theme_tooltips(&theme, window, cx);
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
