//! The preview owns the lifetime of an image drag. Keep only a weak reference so
//! cancellation and drops outside the window need no separate cleanup.
use bay_theme::design::{Depth, corner};
use bay_widgets::ui::shadow;
use gpui::{
    AnyWindowHandle, App, Context, Div, Global, ImageSource, ObjectFit, Pixels, Point, Render,
    Stateful, WeakEntity, Window, div, img, prelude::*, px,
};

pub enum ImageDrag {
    Media(String),
    Capture {
        tab: String,
        generation: u64,
        path: String,
    },
}

struct ActiveImage(AnyWindowHandle, WeakEntity<Preview>);
impl Global for ActiveImage {}

pub fn dragging_image(window: &Window, cx: &App) -> bool {
    cx.has_active_drag()
        && cx.try_global::<ActiveImage>().is_some_and(|active| {
            active.0 == window.window_handle() && active.1.upgrade().is_some()
        })
}

pub fn draggable_image(
    picture: Stateful<Div>,
    drag: ImageDrag,
    image: impl Into<ImageSource>,
) -> Stateful<Div> {
    let image = image.into();
    picture
        .cursor_grab()
        .on_drag(drag, move |_, grab, window, cx| {
            let preview = cx.new(|_| Preview {
                grab,
                image: image.clone(),
            });
            cx.set_global(ActiveImage(window.window_handle(), preview.downgrade()));
            preview
        })
}

struct Preview {
    grab: Point<Pixels>,
    image: ImageSource,
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // GPUI positions the preview at the original image's top left.
        div()
            .relative()
            .left(self.grab.x + px(12.))
            .top(self.grab.y + px(10.))
            .w(px(96.))
            .h(px(64.))
            .pointer_events_none()
            .rounded(px(corner::CONTROL))
            .overflow_hidden()
            .bg(gpui::white())
            .shadow(shadow(Depth::Floating, false))
            .child(
                img(self.image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
    }
}
