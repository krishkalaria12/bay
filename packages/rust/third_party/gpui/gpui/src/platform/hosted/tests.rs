use super::*;
use core::prelude::v1::test;
use std::collections::VecDeque;

#[derive(Default)]
struct HostState {
    queued: RefCell<VecDeque<Box<dyn FnOnce()>>>,
    ready: Cell<bool>,
    fail_submit: Cell<bool>,
    requests: Cell<usize>,
    commands: Cell<usize>,
    reservations: Cell<usize>,
    cancellations: Cell<usize>,
    submissions: RefCell<Vec<HostedFrameParams>>,
    a11y_trees: RefCell<Vec<String>>,
    detached: Cell<usize>,
    errors: RefCell<Vec<String>>,
}

struct Host(Rc<HostState>);
impl Host {
    fn new() -> Rc<Self> {
        let state = Rc::new(HostState::default());
        state.ready.set(true);
        Rc::new(Self(state))
    }
    fn drain(&self) {
        loop {
            let callback = self.0.queued.borrow_mut().pop_front();
            let Some(callback) = callback else {
                break;
            };
            callback();
        }
    }
}

struct Reservation {
    host: Rc<HostState>,
    params: HostedFrameParams,
    submitted: bool,
}
impl HostedFrameReservation for Reservation {
    fn submit(mut self: Box<Self>, _: &HostedFrame, _: &[PaintNativeView]) -> Result<()> {
        self.submitted = true;
        ensure!(
            !self.host.fail_submit.get(),
            "host context lost after reservation"
        );
        self.host.submissions.borrow_mut().push(self.params);
        Ok(())
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.submitted {
            self.host
                .cancellations
                .set(self.host.cancellations.get() + 1);
        }
    }
}
impl HostedWindowHost for Host {
    fn defer(&self, callback: Box<dyn FnOnce()>) {
        self.0.queued.borrow_mut().push_back(callback);
    }
    fn request_frame(&self) {
        self.0.requests.set(self.0.requests.get() + 1);
    }
    fn reserve_frame(
        &self,
        params: HostedFrameParams,
    ) -> Result<Option<Box<dyn HostedFrameReservation>>> {
        self.0.reservations.set(self.0.reservations.get() + 1);
        Ok(self.0.ready.get().then(|| {
            Box::new(Reservation {
                host: self.0.clone(),
                params,
                submitted: false,
            }) as Box<dyn HostedFrameReservation>
        }))
    }
    fn command(&self, command: HostedWindowCommand) -> Result<()> {
        self.0.commands.set(self.0.commands.get() + 1);
        if let HostedWindowCommand::A11yTreeUpdate(json) = command {
            self.0.a11y_trees.borrow_mut().push(json);
        }
        Ok(())
    }
    fn operation_failed(&self, error: anyhow::Error) {
        self.0.errors.borrow_mut().push(error.to_string());
    }
    fn detach(&self) {
        self.0.detached.set(self.0.detached.get() + 1);
    }
}
struct Renderer {
    atlas: Arc<HeadlessAtlas>,
    draws: Rc<Cell<usize>>,
}
impl HostedRenderer for Renderer {
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }
    fn render(&mut self, _: &Scene, size: Size<DevicePixels>) -> Result<HostedFrame> {
        self.draws.set(self.draws.get() + 1);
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
fn state() -> HostedWindowState {
    HostedWindowState {
        bounds: WindowBounds::Windowed(Bounds::new(Point::default(), size(px(400.), px(300.)))),
        content_size: size(px(400.), px(300.)),
        scale_factor: 1.,
        display: None,
        appearance: WindowAppearance::Light,
        active: true,
        visibility: WindowVisibility::Visible,
        hovered: true,
        mouse_position: Point::default(),
        modifiers: Modifiers::default(),
        capslock: Capslock::default(),
    }
}
fn backend(host: &Rc<Host>) -> (HostedWindow, HostedWindowHandle, Rc<Cell<usize>>) {
    let draws = Rc::new(Cell::new(0));
    let renderer = Box::new(Renderer {
        atlas: Arc::default(),
        draws: draws.clone(),
    });
    let (window, handle) = HostedWindow::new(host.clone(), renderer, state()).unwrap();
    (window, handle, draws)
}

#[test]
fn synchronous_hit_queries_are_published_per_generation_and_reject_reservations() {
    let host = Host::new();
    let (window, handle, _) = backend(&host);
    assert!(handle.accepted_generation().is_none());
    assert!(
        handle
            .hit_test_native_view_now(1, Point::default())
            .is_err()
    );
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    window.publish_native_view_hit_test(Rc::new(|_| Some(NativeViewId::for_test(0))));
    assert_eq!(handle.accepted_generation(), Some(1));
    assert_eq!(
        handle
            .hit_test_native_view_now(1, Point::default())
            .unwrap(),
        Some(NativeViewId::for_test(0))
    );
    assert!(
        handle
            .hit_test_native_view_now(2, Point::default())
            .is_err()
    );
    assert!(window.present_scene(&Scene::default()));
    assert_eq!(handle.accepted_generation(), Some(2));
    assert_eq!(
        handle
            .hit_test_native_view_now(2, Point::default())
            .unwrap(),
        Some(NativeViewId::for_test(0))
    );

    assert_eq!(window.reserve_frame(), Some(true));
    assert!(
        handle
            .hit_test_native_view_now(1, Point::default())
            .is_err()
    );
    drop(window);
    assert!(handle.accepted_generation().is_none());
}

#[test]
fn native_commands_wait_for_submission_and_expire_after_drop() {
    let host = Host::new();
    let (mut window, _, _) = backend(&host);
    assert_eq!(window.reserve_frame(), Some(true));
    window.resize(size(px(600.), px(400.)));
    assert_eq!(host.0.commands.get(), 0);
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    host.drain();
    assert_eq!(host.0.commands.get(), 1);
    assert_eq!(host.0.cancellations.get(), 0);
    assert_eq!(window.reserve_frame(), Some(true));
    window.resize(size(px(800.), px(500.)));
    drop(window);
    host.drain();
    assert_eq!(host.0.commands.get(), 1);
    assert_eq!(host.0.cancellations.get(), 1);
}

#[test]
fn backpressure_waits_for_ready_without_polling() {
    let host = Host::new();
    let (window, handle, draws) = backend(&host);
    host.0.ready.set(false);
    assert_eq!(window.reserve_frame(), Some(false));
    for _ in 0..5 {
        window.schedule_frame();
        window.frame_waker().unwrap()();
        assert_eq!(window.reserve_frame(), Some(false));
    }
    assert_eq!(host.0.reservations.get(), 1);
    assert_eq!(host.0.requests.get(), 0);
    assert_eq!(draws.get(), 0);
    host.0.ready.set(true);
    handle.resource_ready();
    handle.resource_ready();
    assert_eq!(host.0.requests.get(), 0);
    host.drain();
    assert_eq!(host.0.requests.get(), 1);
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    assert_eq!(host.0.submissions.borrow()[0].generation, 1);
}

#[test]
fn resize_cancels_reservation_and_reserves_consistent_new_geometry() {
    let host = Host::new();
    let (window, handle, _) = backend(&host);
    assert_eq!(window.reserve_frame(), Some(true));
    let mut next = state();
    next.content_size = size(px(100.25), px(80.5));
    next.scale_factor = 2.;
    handle.update_state(next).unwrap();
    assert_eq!(window.content_size(), state().content_size);
    host.drain();
    assert_eq!(host.0.cancellations.get(), 1);
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    assert_eq!(
        host.0.submissions.borrow()[0],
        HostedFrameParams {
            generation: 1,
            pixel_width: 201,
            pixel_height: 161,
            scale_factor: 2.,
        }
    );
}

#[test]
fn post_reservation_failure_detaches_and_closes_once() {
    let host = Host::new();
    let (window, handle, _) = backend(&host);
    let closes = Rc::new(Cell::new(0));
    let count = closes.clone();
    window.on_close(Box::new(move || count.set(count.get() + 1)));
    host.0.fail_submit.set(true);
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(false));
    assert_eq!(host.0.detached.get(), 1);
    assert_eq!(closes.get(), 0);
    handle.closed();
    handle.resource_ready();
    host.drain();
    assert_eq!(closes.get(), 1);
    drop(window);
    host.drain();
    assert_eq!(host.0.detached.get(), 1);
    assert_eq!(closes.get(), 1);
    assert!(host.0.submissions.borrow().is_empty());
}

#[test]
fn queued_replies_complete_once_after_drop() {
    let host = Host::new();
    let (window, handle, _) = backend(&host);
    let replies = Rc::new(Cell::new(0));
    let count = replies.clone();
    handle.hit_test_native_view(1, Point::default(), move |result| {
        assert!(result.is_err());
        count.set(count.get() + 1);
    });
    assert_eq!(replies.get(), 0);
    drop(window);
    host.drain();
    assert_eq!(replies.get(), 1);
}

#[test]
fn stale_hit_query_never_calls_gpui_and_input_remains_available_during_backpressure() {
    let host = Host::new();
    let (window, handle, _) = backend(&host);
    assert_eq!(window.reserve_frame(), Some(true));
    assert_eq!(window.draw_before_commit(&Scene::default()), Some(true));
    window.on_hit_test_native_view(Box::new(|_| panic!("stale hit test reached GPUI")));
    let replies = Rc::new(Cell::new(0));
    let count = replies.clone();
    handle.hit_test_native_view(0, Point::default(), move |result| {
        assert!(result.is_err());
        count.set(count.get() + 1);
    });
    host.0.ready.set(false);
    assert_eq!(window.reserve_frame(), Some(false));
    window.on_input(Box::new(|_| DispatchEventResult {
        propagate: true,
        default_prevented: false,
    }));
    let count = replies.clone();
    handle.dispatch_input(key(), move |result| {
        assert!(result.unwrap().propagate);
        count.set(count.get() + 1);
    });
    host.drain();
    assert_eq!(replies.get(), 2);
}

fn key() -> PlatformInput {
    PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke::parse("a").unwrap(),
        is_held: false,
        prefer_character_input: false,
    })
}

struct View {
    focus: FocusHandle,
    revision: usize,
    rendered: Rc<Cell<usize>>,
    presses: Rc<RefCell<Vec<usize>>>,
    native_view: Option<NativeView>,
}
impl Render for View {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.rendered.set(self.rendered.get() + 1);
        let revision = self.revision;
        let presses = self.presses.clone();
        let mouse_presses = self.presses.clone();
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(move |_, _, _| presses.borrow_mut().push(revision))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                mouse_presses.borrow_mut().push(revision)
            })
            .child(
                div()
                    .absolute()
                    .left(px(100.))
                    .top(px(0.))
                    .size(px(100.))
                    .children(self.native_view.clone()),
            )
    }
}
struct Attachment(Rc<Cell<usize>>);
impl Drop for Attachment {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

fn open_test_window(cx: &mut TestAppContext, platform_window: HostedWindow) -> WindowHandle<View> {
    cx.update(|app| {
        app.mode = crate::app::GpuiMode::Production;
        app.open_platform_window(
            WindowOptions::default(),
            Box::new(platform_window),
            |_, app| {
                app.new(|cx| View {
                    focus: cx.focus_handle(),
                    revision: 1,
                    rendered: Rc::default(),
                    presses: Rc::default(),
                    native_view: None,
                })
            },
        )
        .unwrap()
    })
}

#[gpui::test]
fn callback_only_frames_release_capacity_and_keep_native_hits_available(cx: &mut TestAppContext) {
    let host = Host::new();
    let (platform_window, handle, draws) = backend(&host);
    let window = open_test_window(cx, platform_window);
    let callbacks = Rc::new(Cell::new(0));
    let count = callbacks.clone();
    window
        .update(cx, |_, window, _| {
            assert!(!window.invalidator.is_dirty());
            window.on_next_frame(move |_, _| count.set(count.get() + 1));
        })
        .unwrap();
    let cancellations = host.0.cancellations.get();
    handle.request_frame(RequestFrameOptions::default());
    host.drain();

    assert_eq!(callbacks.get(), 1);
    assert_eq!(draws.get(), 1, "the callback did not request a draw");
    assert_eq!(host.0.cancellations.get(), cancellations + 1);
    assert_eq!(handle.accepted_generation(), Some(1));
    assert_eq!(
        handle
            .hit_test_native_view_now(1, Point::default())
            .unwrap(),
        None,
        "a no-draw frame must not leave native input blocked by a reservation"
    );
}

#[gpui::test]
fn presentation_only_demand_survives_capacity_deferral_and_a_default_retry(
    cx: &mut TestAppContext,
) {
    let host = Host::new();
    let (platform_window, handle, draws) = backend(&host);
    let window = open_test_window(cx, platform_window);
    window
        .update(cx, |_, window, _| {
            assert!(!window.invalidator.is_dirty());
            assert!(window.next_frame_callbacks.borrow().is_empty());
        })
        .unwrap();

    host.0.ready.set(false);
    handle.request_frame(RequestFrameOptions {
        require_presentation: true,
        ..Default::default()
    });
    host.drain();
    assert_eq!(draws.get(), 1);

    host.0.ready.set(true);
    handle.resource_ready();
    host.drain();
    handle.request_frame(RequestFrameOptions::default());
    host.drain();

    assert_eq!(
        draws.get(),
        2,
        "the cached presentation request must survive"
    );
    assert_eq!(host.0.submissions.borrow().last().unwrap().generation, 2);
    handle.request_frame(RequestFrameOptions::default());
    host.drain();
    assert_eq!(
        draws.get(),
        2,
        "successful presentation clears retry demand"
    );
}

#[gpui::test]
fn next_frame_callbacks_wait_for_capacity_and_cached_scenes_can_present(cx: &mut TestAppContext) {
    let host = Host::new();
    let (platform_window, handle, draws) = backend(&host);
    let window = cx.update(|app| {
        app.mode = crate::app::GpuiMode::Production;
        app.open_platform_window(
            WindowOptions::default(),
            Box::new(platform_window),
            |_, app| {
                app.new(|cx| View {
                    focus: cx.focus_handle(),
                    revision: 1,
                    rendered: Rc::default(),
                    presses: Rc::default(),
                    native_view: None,
                })
            },
        )
        .unwrap()
    });
    let callbacks = Rc::new(Cell::new(0));
    let count = callbacks.clone();
    window
        .update(cx, |_, window, _| {
            window.on_next_frame(move |_, _| count.set(count.get() + 1))
        })
        .unwrap();
    host.0.ready.set(false);
    handle.request_frame(RequestFrameOptions {
        require_presentation: true,
        ..Default::default()
    });
    host.drain();
    assert_eq!(callbacks.get(), 0);
    window
        .update(cx, |_, window, _| {
            assert_eq!(window.next_frame_callbacks.borrow().len(), 1)
        })
        .unwrap();
    assert_eq!(draws.get(), 1);
    host.0.ready.set(true);
    handle.resource_ready();
    host.drain();
    handle.request_frame(RequestFrameOptions::default());
    host.drain();
    assert_eq!(callbacks.get(), 1);
    assert_eq!(
        draws.get(),
        2,
        "an accepted cached scene still uploads a real overlay"
    );
}

#[gpui::test]
fn core_keeps_callbacks_hits_and_leases_until_an_accepted_successor(cx: &mut TestAppContext) {
    let host = Host::new();
    let (platform_window, handle, draws) = backend(&host);
    let rendered = Rc::new(Cell::new(0));
    let presses = Rc::new(RefCell::new(Vec::new()));
    let dropped = Rc::new(Cell::new(0));
    let window = cx.update(|app| {
        app.mode = crate::app::GpuiMode::Production;
        app.open_platform_window(
            WindowOptions::default(),
            Box::new(platform_window),
            |window, app| {
                let native = NativeView::with_attachment(window, app, |_| {
                    Ok(Box::new(Attachment(dropped.clone())))
                })
                .unwrap();
                let focus = app.focus_handle();
                window.focus(&focus, app);
                app.new(|_| View {
                    focus,
                    revision: 1,
                    rendered: rendered.clone(),
                    presses: presses.clone(),
                    native_view: Some(native),
                })
            },
        )
        .unwrap()
    });
    assert_eq!(draws.get(), 1);
    assert_eq!(rendered.get(), 1);
    // Remove the native view from the model while capacity is unavailable.
    host.0.ready.set(false);
    window
        .update(cx, |view, window, cx| {
            view.revision = 2;
            if let Some(native) = view.native_view.take() {
                window.set_native_view_corner_radius(&native, px(50.));
            }
            window.refresh();
            cx.notify();
        })
        .unwrap();
    assert_eq!(draws.get(), 1);
    assert_eq!(rendered.get(), 1);
    assert_eq!(
        dropped.get(),
        0,
        "the accepted native placement retains its attachment"
    );
    let accepted = window
        .update(cx, |_, window, _| {
            window
                .rendered_frame
                .scene
                .attached_native_views()
                .next()
                .unwrap()
                .id
        })
        .unwrap();
    let synchronous_hit = cx.update(|_| {
        handle
            .hit_test_native_view_now(1, point(px(101.), px(1.)))
            .unwrap()
    });
    assert_eq!(
        synchronous_hit,
        Some(accepted),
        "native hit queries must not reborrow App"
    );
    let query = Rc::new(RefCell::new(None));
    let reply = query.clone();
    handle.hit_test_native_view(1, point(px(101.), px(1.)), move |result| {
        *reply.borrow_mut() = Some(result.unwrap());
    });
    handle.dispatch_input(key(), |result| {
        result.unwrap();
    });
    handle.dispatch_input(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(10.), px(10.)),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        |result| {
            result.unwrap();
        },
    );
    host.drain();
    assert_eq!(*query.borrow(), Some(Some(accepted)));
    assert_eq!(
        *presses.borrow(),
        vec![1, 1],
        "backpressure must preserve accepted key and pointer callbacks"
    );
    assert_eq!(rendered.get(), 1);
    host.0.ready.set(true);
    handle.resource_ready();
    host.drain();
    handle.request_frame(RequestFrameOptions {
        require_presentation: true,
        ..Default::default()
    });
    host.drain();
    assert_eq!(dropped.get(), 1);
    assert_eq!(host.0.submissions.borrow().last().unwrap().generation, 2);
    assert_eq!(
        draws.get(),
        2,
        "precommit submission must not be presented twice"
    );
}

#[test]
fn a11y_tree_serialization_and_action_decoding_roundtrip() {
    let root_id = accesskit::NodeId(0);
    let button_id = accesskit::NodeId(0x9000_0000_0000_0042);
    let input_id = accesskit::NodeId(42);
    let switch_id = accesskit::NodeId(99);

    let mut root = accesskit::Node::new(accesskit::Role::Window);
    root.set_label("Bay Browser");
    root.set_children(vec![button_id, input_id, switch_id]);

    let mut button = accesskit::Node::new(accesskit::Role::Button);
    button.set_label("New Tab");
    button.set_description("Opens a new tab");
    button.set_bounds(accesskit::Rect {
        x0: 20.0,
        y0: 40.0,
        x1: 220.0,
        y1: 100.0,
    });
    button.add_action(accesskit::Action::Click);
    button.add_action(accesskit::Action::Focus);
    button.add_action(accesskit::Action::Blur);

    let mut input = accesskit::Node::new(accesskit::Role::PasswordInput);
    input.set_label("Passphrase");
    input.set_value("secret");
    input.set_placeholder("Enter passphrase");
    input.add_action(accesskit::Action::Focus);
    input.add_action(accesskit::Action::SetValue);

    let mut switch = accesskit::Node::new(accesskit::Role::Switch);
    switch.set_label("High Contrast");
    switch.set_toggled(accesskit::Toggled::True);
    switch.set_expanded(false);
    switch.set_selected(true);
    switch.set_disabled();

    let update = accesskit::TreeUpdate {
        nodes: vec![
            (root_id, root),
            (button_id, button),
            (input_id, input),
            (switch_id, switch),
        ],
        tree: Some(accesskit::Tree::new(root_id)),
        tree_id: accesskit::TreeId::ROOT,
        focus: button_id,
    };

    let json_text = serialize_a11y_tree_update(&update, 2.0);
    let parsed: serde_json::Value = serde_json::from_str(&json_text).unwrap();
    assert_eq!(parsed["root"], "0");
    assert_eq!(parsed["focus"], button_id.0.to_string());

    let nodes = parsed["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 4);
    assert_eq!(nodes[0]["children"][0], button_id.0.to_string());

    assert_eq!(nodes[1]["id"], button_id.0.to_string());
    assert_eq!(nodes[1]["role"], "Button");
    assert_eq!(nodes[1]["label"], "New Tab");
    assert_eq!(nodes[1]["description"], "Opens a new tab");
    assert_eq!(
        nodes[1]["bounds"],
        serde_json::json!([10.0, 20.0, 100.0, 30.0])
    );
    assert_eq!(nodes[1]["focusable"], true);
    assert_eq!(
        nodes[1]["actions"],
        serde_json::json!(["click", "focus", "blur"])
    );

    assert_eq!(nodes[2]["role"], "PasswordInput");
    assert_eq!(nodes[2]["value"], "secret");
    assert_eq!(nodes[2]["placeholder"], "Enter passphrase");
    assert_eq!(nodes[2]["protected"], true);
    assert_eq!(
        nodes[2]["actions"],
        serde_json::json!(["focus", "setValue"])
    );

    assert_eq!(nodes[3]["toggled"], "True");
    assert_eq!(nodes[3]["expanded"], false);
    assert_eq!(nodes[3]["selected"], true);
    assert_eq!(nodes[3]["disabled"], true);

    for (raw, expected_action, expected_data) in [
        (r#"{"action":"click"}"#, accesskit::Action::Click, None),
        (r#"{"action":"focus"}"#, accesskit::Action::Focus, None),
        (r#"{"action":"blur"}"#, accesskit::Action::Blur, None),
        (
            r#"{"action":"setValue","value":"hello world"}"#,
            accesskit::Action::SetValue,
            Some(accesskit::ActionData::Value("hello world".into())),
        ),
    ] {
        let req = decode_a11y_action(button_id.0, raw).unwrap();
        assert_eq!(req.action, expected_action);
        assert_eq!(req.target_tree, accesskit::TreeId::ROOT);
        assert_eq!(req.target_node, button_id);
        assert_eq!(req.data, expected_data);
    }

    assert!(decode_a11y_action(1, r#"{"action":"setValue"}"#).is_none());
    assert!(decode_a11y_action(1, r#"{"action":"unknown"}"#).is_none());
    assert!(decode_a11y_action(1, "not-json").is_none());
}

#[test]
fn hosted_window_a11y_activation_updates_and_actions() {
    let host = Host::new();
    let (window, handle, _) = backend(&host);

    // Request activation before a11y_init to verify deferred activation once initialized.
    handle.activate_a11y();
    host.drain();

    let activations = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let deactivations = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let actions = Arc::new(std::sync::Mutex::new(Vec::<accesskit::ActionRequest>::new()));

    let act_count = activations.clone();
    let deact_count = deactivations.clone();
    let recorded_actions = actions.clone();
    window.a11y_init(A11yCallbacks {
        activation: Box::new(move || {
            act_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let root = accesskit::Node::new(accesskit::Role::Window);
            Some(accesskit::TreeUpdate {
                nodes: vec![(accesskit::NodeId(0), root)],
                tree: Some(accesskit::Tree::new(accesskit::NodeId(0))),
                tree_id: accesskit::TreeId::ROOT,
                focus: accesskit::NodeId(0),
            })
        }),
        action: Box::new(move |req| {
            recorded_actions.lock().unwrap().push(req);
        }),
        deactivation: Box::new(move || {
            deact_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }),
    });
    host.drain();

    assert_eq!(activations.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(host.0.a11y_trees.borrow().len(), 1);

    let req = decode_a11y_action(7, r#"{"action":"setValue","value":"abc"}"#).unwrap();
    handle.dispatch_a11y_action(req.clone());
    host.drain();
    assert_eq!(*actions.lock().unwrap(), vec![req]);

    drop(window);
    assert_eq!(deactivations.load(std::sync::atomic::Ordering::SeqCst), 1);
}
