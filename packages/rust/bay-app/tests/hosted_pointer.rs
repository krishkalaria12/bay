//! Public hosted-backend regression tests. Native input and windows are mocked.
use core::prelude::v1::test;
use gpui::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::Arc,
};

#[derive(Default)]
struct Host {
    queued: RefCell<VecDeque<Box<dyn FnOnce()>>>,
    ready: Cell<bool>,
}
impl Host {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            ready: Cell::new(true),
            ..Default::default()
        })
    }
    fn drain(&self) {
        loop {
            let next = self.queued.borrow_mut().pop_front();
            let Some(next) = next else {
                break;
            };
            next();
        }
    }
}
struct Reservation;
impl HostedFrameReservation for Reservation {
    fn submit(self: Box<Self>, _: &HostedFrame, _: &[PaintNativeView]) -> Result<()> {
        Ok(())
    }
}
impl HostedWindowHost for Host {
    fn defer(&self, callback: Box<dyn FnOnce()>) {
        self.queued.borrow_mut().push_back(callback);
    }
    fn request_frame(&self) {}
    fn reserve_frame(
        &self,
        _: HostedFrameParams,
    ) -> Result<Option<Box<dyn HostedFrameReservation>>> {
        Ok(self
            .ready
            .get()
            .then(|| Box::new(Reservation) as Box<dyn HostedFrameReservation>))
    }
    fn command(&self, _: HostedWindowCommand) -> Result<()> {
        Ok(())
    }
    fn operation_failed(&self, error: anyhow::Error) {
        panic!("{error}");
    }
    fn detach(&self) {}
}
struct Renderer(Arc<HeadlessAtlas>);
impl HostedRenderer for Renderer {
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.clone()
    }
    fn render(&mut self, _: &Scene, size: Size<DevicePixels>) -> Result<HostedFrame> {
        let pixel_width = size.width.0 as u32;
        let pixel_height = size.height.0 as u32;
        let stride_bytes = pixel_width as usize * 4;
        Ok(HostedFrame {
            pixel_width,
            pixel_height,
            stride_bytes,
            rgba: vec![0; stride_bytes * pixel_height as usize],
        })
    }
}
fn backend(host: &Rc<Host>) -> (HostedWindow, HostedWindowHandle) {
    HostedWindow::new(
        host.clone(),
        Box::new(Renderer(Arc::default())),
        HostedWindowState {
            bounds: WindowBounds::Windowed(Bounds::new(Point::default(), size(px(10.), px(10.)))),
            content_size: size(px(10.), px(10.)),
            scale_factor: 1.,
            display: None,
            appearance: WindowAppearance::Light,
            active: true,
            visibility: WindowVisibility::Visible,
            hovered: true,
            mouse_position: Point::default(),
            modifiers: Modifiers::default(),
            capslock: Capslock::default(),
        },
    )
    .unwrap()
}

fn pointer_down() -> PlatformInput {
    PlatformInput::MouseDown(crate::MouseDownEvent {
        position: Point::default(),
        modifiers: Modifiers::default(),
        button: crate::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    })
}
#[test]
fn native_pointer_observation_cannot_click_an_intervening_accepted_overlay() {
    let host = Host::new();
    let (window, handle) = backend(&host);
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    let generation = handle.accepted_generation().unwrap();
    let replies = Rc::new(Cell::new(0));
    let count = replies.clone();
    handle.observe_native_pointer(generation, pointer_down(), move |result| {
        assert!(result.is_err());
        count.set(count.get() + 1);
    });
    // Chrome's observation has already crossed the C++ queue, but the App
    // queue has not run. Accepting an overlay here must still invalidate it.
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    window.on_input(Box::new(|_| panic!("old native click reached a new scene")));
    host.drain();
    assert_eq!(replies.get(), 1);
}
#[test]
fn native_pointer_outside_click_still_observes_the_same_scene_during_backpressure() {
    let host = Host::new();
    let (window, handle) = backend(&host);
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    let generation = handle.accepted_generation().unwrap();
    let clicks = Rc::new(Cell::new(0));
    let count = clicks.clone();
    window.on_input(Box::new(move |input| {
        assert!(matches!(input, PlatformInput::MouseDown(_)));
        count.set(count.get() + 1);
        DispatchEventResult {
            propagate: false,
            default_prevented: true,
        }
    }));
    host.ready.set(false);
    assert_eq!(window.reserve_frame(), Some(false));
    handle.observe_native_pointer(generation, pointer_down(), |result| {
        assert!(result.is_ok());
    });
    assert_eq!(clicks.get(), 0);
    host.drain();
    assert_eq!(clicks.get(), 1);
}
