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
    PlatformInput::MouseDown(MouseDownEvent {
        position: Point::default(),
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    })
}
#[test]
fn interface_scale_converts_physical_input_but_keeps_pinch_zoom_and_wheel_notches() {
    let at = point(px(125.), px(250.));
    let logical = point(px(100.), px(200.));
    for (delta, expected) in [
        (ScrollDelta::Pixels(at), ScrollDelta::Pixels(logical)),
        (
            ScrollDelta::Lines(point(0., 3.)),
            ScrollDelta::Lines(point(0., 3.)),
        ),
    ] {
        let mut event = PlatformInput::Scroll(ScrollEvent {
            position: at,
            delta,
            ..Default::default()
        });
        event.convert_to_interface_coordinates(1.25);
        let PlatformInput::Scroll(event) = event else {
            unreachable!()
        };
        assert_eq!(event.position, logical);
        match (event.delta, expected) {
            (ScrollDelta::Pixels(actual), ScrollDelta::Pixels(want)) => assert_eq!(actual, want),
            (ScrollDelta::Lines(actual), ScrollDelta::Lines(want)) => assert_eq!(actual, want),
            _ => panic!("scroll units changed"),
        }
    }
    let mut event = PlatformInput::Pinch(PinchEvent {
        position: at,
        delta: 0.25,
        ..Default::default()
    });
    event.convert_to_interface_coordinates(1.25);
    let PlatformInput::Pinch(event) = event else {
        unreachable!()
    };
    assert_eq!(event.position, logical);
    assert_eq!(event.delta, 0.25);
}

#[test]
fn interface_scale_maps_pointer_and_drop_to_the_same_narrow_tab() {
    for scale in [1., 1.1, 1.25] {
        let target = point(px(160.), px(32.));
        let position = target * scale;
        let mut down = PlatformInput::MouseDown(MouseDownEvent {
            position,
            ..Default::default()
        });
        let mut drop = PlatformInput::FileDrop(FileDropEvent::Submit { position });
        down.convert_to_interface_coordinates(scale);
        drop.convert_to_interface_coordinates(scale);
        let PlatformInput::MouseDown(down) = down else {
            unreachable!()
        };
        let PlatformInput::FileDrop(FileDropEvent::Submit { position }) = drop else {
            unreachable!()
        };
        assert_eq!(position, target);
        assert_eq!(down.position, target);
    }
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
