//! Exercise the production adapter with mock native frames and a CPU-only renderer.
#![cfg(feature = "chromium-host-tests")]
#![allow(dead_code)]

#[path = "../../src/chromium/host.rs"]
mod adapter;

use bay_engine::chromium::{self as engine, ffi, shell};
use gpui::{HostedFrame, HostedRenderer, PlatformWindow};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    ffi::c_void,
    rc::Rc,
    sync::Arc,
};

struct Native {
    delegate: ffi::WindowDelegate,
    detached: bool,
}
thread_local! {
    static NATIVE: RefCell<HashMap<usize, Native>> = RefCell::new(HashMap::new());
    static NEXT: Cell<usize> = const { Cell::new(1) };
    static TASKS: RefCell<VecDeque<(ffi::TaskFn, *mut c_void)>> = const { RefCell::new(VecDeque::new()) };
    static CLOSED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static RELEASED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static A11Y_TREES: RefCell<Vec<(usize, String)>> = const { RefCell::new(Vec::new()) };
    static CURSORS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static FAIL_RENDER: Cell<bool> = const { Cell::new(false) };
}
unsafe extern "C" fn post(_: *mut c_void, task: ffi::TaskFn, context: *mut c_void) {
    TASKS.with_borrow_mut(|tasks| tasks.push_back((task, context)));
}
fn drain() {
    while let Some((task, context)) = TASKS.with_borrow_mut(VecDeque::pop_front) {
        unsafe {
            task(context, 1);
        }
    }
}
unsafe extern "C" fn create(
    _: *mut c_void,
    _: *const ffi::WindowParams,
    delegate: *const ffi::WindowDelegate,
) -> *mut ffi::Window {
    let id = NEXT.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    NATIVE.with_borrow_mut(|windows| {
        windows.insert(
            id,
            Native {
                delegate: unsafe { *delegate },
                detached: false,
            },
        )
    });
    std::ptr::without_provenance_mut(id)
}
unsafe extern "C" fn state(
    _: *mut c_void,
    _: *mut ffi::Window,
    state: *mut ffi::WindowState,
) -> i32 {
    unsafe {
        (*state).content_width = 20.;
        (*state).content_height = 20.;
        (*state).scale_factor = 1.;
    }
    1
}
fn native_detach(id: usize) {
    let delegate = NATIVE.with_borrow_mut(|windows| {
        let window = windows.get_mut(&id).unwrap();
        if std::mem::replace(&mut window.detached, true) {
            None
        } else {
            Some(window.delegate)
        }
    });
    if let Some(delegate) = delegate {
        unsafe {
            delegate.detached.unwrap()(delegate.context);
        }
    }
}
unsafe extern "C" fn detach(_: *mut c_void, window: *mut ffi::Window) {
    native_detach(window.addr());
}
unsafe extern "C" fn close(_: *mut c_void, window: *mut ffi::Window) {
    CLOSED.with_borrow_mut(|closed| {
        if !closed.contains(&window.addr()) {
            closed.push(window.addr());
        }
    });
    native_detach(window.addr());
}
unsafe extern "C" fn release(_: *mut c_void, window: *mut ffi::Window) {
    RELEASED.with_borrow_mut(|all| all.push(window.addr()));
}
unsafe extern "C" fn set_a11y_tree(_: *mut c_void, window: *mut ffi::Window, json: ffi::Str) {
    A11Y_TREES.with_borrow_mut(|all| all.push((window.addr(), unsafe { json.to_string() })));
}
unsafe extern "C" fn set_cursor(_: *mut c_void, _: *mut ffi::Window, cursor: u32) {
    CURSORS.with_borrow_mut(|all| all.push(cursor));
}
unsafe extern "C" fn reserve(
    _: *mut c_void,
    _: *mut ffi::Window,
    _: *const ffi::FrameParams,
    token: *mut u64,
) -> i32 {
    unsafe {
        *token = 1;
    }
    0
}
macro_rules! stub {
    (($($arg:ty),*) -> $result:ty, $value:expr) => {{
        unsafe extern "C" fn call($(_: $arg),*) -> $result { $value }
        Some(call as unsafe extern "C" fn($($arg),*) -> $result)
    }};
}
fn setup() {
    setup_with(|_| {});
}
fn setup_with(configure: impl FnOnce(&mut ffi::HostApi)) {
    engine::uninstall();
    NATIVE.with_borrow_mut(HashMap::clear);
    CLOSED.with_borrow_mut(Vec::clear);
    RELEASED.with_borrow_mut(Vec::clear);
    A11Y_TREES.with_borrow_mut(Vec::clear);
    CURSORS.with_borrow_mut(Vec::clear);
    FAIL_RENDER.set(false);
    let mut api = ffi::HostApi {
        abi_version: ffi::ABI_VERSION,
        struct_size: size_of::<ffi::HostApi>() as u32,
        host: std::ptr::null_mut(),
        post_task: Some(post),
        reply_quit: stub!((*mut c_void, i32) -> (), ()),
        request_quit: stub!((*mut c_void) -> (), ()),
        set_dispatch_watch: stub!((*mut c_void, i32, i64) -> (), ()),
        engine_abi_version: stub!((*mut c_void) -> i32, 1),
        engine_call: stub!((*mut c_void, ffi::Str, ffi::Str, ffi::Str, ffi::EngineReplyFn, *mut c_void) -> (), ()),
        service_invoke: stub!((*mut c_void, *mut ffi::Window, ffi::Str, ffi::Str, ffi::Str, ffi::ReplyFn, *mut c_void) -> (), ()),
        window_create: Some(create),
        window_retain: stub!((*mut c_void, *mut ffi::Window) -> (), ()),
        window_release: Some(release),
        window_close: Some(close),
        window_show: stub!((*mut c_void, *mut ffi::Window, u32) -> (), ()),
        window_place: stub!((*mut c_void, *mut ffi::Window, *const ffi::WindowFrame, f64, f64) -> (), ()),
        window_get_state: Some(state),
        window_command: stub!((*mut c_void, *mut ffi::Window, u32) -> i32, 1),
        window_set_title: stub!((*mut c_void, *mut ffi::Window, ffi::Str) -> (), ()),
        window_set_opacity: stub!((*mut c_void, *mut ffi::Window, f32) -> (), ()),
        window_set_text_input: stub!((*mut c_void, *mut ffi::Window, *const ffi::TextInput) -> (), ()),
        window_request_frame: stub!((*mut c_void, *mut ffi::Window) -> (), ()),
        reply_key: stub!((*mut c_void, *mut ffi::Window, u64, i32) -> i32, 1),
        frame_reserve: Some(reserve),
        frame_submit: stub!((*mut c_void, *mut ffi::Window, u64, *const ffi::Frame) -> i32, 0),
        frame_cancel: stub!((*mut c_void, *mut ffi::Window, u64) -> i32, 1),
        page_mount: stub!((*mut c_void, *mut ffi::Window, ffi::Str, ffi::MountFn, *mut c_void) -> (), ()),
        page_attach: stub!((*mut c_void, *mut ffi::Window, u64, u64) -> i32, 1),
        page_detach: stub!((*mut c_void, *mut ffi::Window, u64) -> i32, 1),
        page_activate: stub!((*mut c_void, *mut ffi::Window, u64) -> i32, 1),
        page_focus: stub!((*mut c_void, *mut ffi::Window, u64) -> i32, 1),
        page_unmount: stub!((*mut c_void, *mut ffi::Window, u64) -> i32, 1),
        page_command: stub!((*mut c_void, *mut ffi::Window, u64, ffi::Str, ffi::Str, ffi::ReplyFn, *mut c_void) -> (), ()),
        window_detach: Some(detach),
        page_release_offer: stub!((*mut c_void, ffi::Str) -> (), ()),
        window_set_a11y_tree: Some(set_a11y_tree),
        window_set_cursor: Some(set_cursor),
        page_loading_pill: None,
    };
    configure(&mut api);
    let params = ffi::StartParams {
        struct_size: size_of::<ffi::StartParams>() as u32,
        document_root: ffi::Str::new("/unused"),
        args: std::ptr::null(),
        arg_count: 0,
        user_data_root: ffi::Str::new("/unused"),
    };
    unsafe {
        engine::install(&api, &params).unwrap();
    }
}
struct Renderer(Arc<gpui::HeadlessAtlas>);
impl HostedRenderer for Renderer {
    fn sprite_atlas(&self) -> Arc<dyn gpui::PlatformAtlas> {
        self.0.clone()
    }
    fn render(
        &mut self,
        _: &gpui::Scene,
        size: gpui::Size<gpui::DevicePixels>,
    ) -> gpui::Result<HostedFrame> {
        anyhow::ensure!(!FAIL_RENDER.get(), "simulated renderer failure");
        let width = size.width.0 as u32;
        let height = size.height.0 as u32;
        Ok(HostedFrame {
            pixel_width: width,
            pixel_height: height,
            stride_bytes: width as usize * 4,
            rgba: vec![0; width as usize * height as usize * 4],
        })
    }
}
fn backend(
    auxiliary: bool,
) -> (
    shell::ChromeWindow,
    Rc<adapter::Adapter>,
    Box<dyn PlatformWindow>,
) {
    let chrome = if auxiliary {
        shell::ChromeWindow::make_auxiliary(
            "settings",
            shell::AuxiliaryWindowKind::Settings,
            "Settings",
            [820., 640.],
            [720., 480.],
        )
    } else {
        shell::ChromeWindow::make("browser", "", true, false)
    }
    .unwrap();
    let adapter = adapter::Adapter::new(&chrome);
    let backend = adapter
        .backend_with_renderer(Box::new(Renderer(Arc::default())))
        .unwrap();
    (chrome, adapter, backend)
}
struct View;
impl gpui::Render for View {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::Empty
    }
}
fn request_close(window: &shell::ChromeWindow) {
    let delegate = NATIVE.with_borrow(|all| all[&window.native().addr()].delegate);
    unsafe {
        delegate.state.unwrap()(
            delegate.context,
            ffi::WINDOW_EVENT_CLOSE_REQUEST,
            &window.state(),
        );
    }
}
#[test]
fn native_utility_close_obeys_veto_then_approval_and_releases_owner() {
    setup();
    let (chrome, adapter, backend) = backend(true);
    let weak = Rc::downgrade(&adapter);
    let approved = Rc::new(Cell::new(false));
    let approve = approved.clone();
    backend.on_should_close(Box::new(move || approve.get()));
    request_close(&chrome);
    drain();
    assert!(CLOSED.with_borrow(Vec::is_empty));
    approved.set(true);
    request_close(&chrome);
    drain();
    assert_eq!(CLOSED.with_borrow(Clone::clone), [chrome.native().addr()]);
    drop(backend);
    drop(adapter);
    drop(chrome);
    drain();
    assert!(weak.upgrade().is_none());
    assert_eq!(RELEASED.with_borrow(Vec::len), 1);
    engine::uninstall();
}
#[test]
fn the_host_draws_gpuis_cursor_and_hears_only_changes() {
    setup();
    let (chrome, adapter, backend) = backend(false);
    for style in [
        gpui::CursorStyle::Arrow,
        gpui::CursorStyle::IBeam,
        gpui::CursorStyle::IBeam,
        gpui::CursorStyle::PointingHand,
        gpui::CursorStyle::Arrow,
    ] {
        assert!(backend.set_cursor_style(style));
    }
    drain();
    assert_eq!(
        CURSORS.with_borrow(Clone::clone),
        [ffi::CURSOR_TEXT, ffi::CURSOR_POINTER, ffi::CURSOR_ARROW]
    );
    drop(backend);
    drop(adapter);
    drop(chrome);
    drain();
    engine::uninstall();
}
#[test]
fn programmatic_remove_closes_owned_utilities_and_only_detaches_borrowed_browsers() {
    setup();
    for owned in [true, false] {
        let (chrome, adapter, backend) = backend(owned);
        let id = chrome.native().addr();
        let handle = gpui::WindowHandle::<View>::new(gpui::WindowId::from(id as u64)).into();
        adapter::register(handle, &adapter);
        assert_eq!(
            adapter::registered_window(handle).unwrap().native(),
            chrome.native()
        );
        drop(backend);
        drain();
        assert_eq!(CLOSED.with_borrow(|all| all.contains(&id)), owned);
        assert!(!chrome.is_live());
        assert!(adapter::registered_window(handle).is_none());
        drop(adapter);
        drop(chrome);
    }
    assert_eq!(RELEASED.with_borrow(Vec::len), 2);
    engine::uninstall();
}
#[test]
fn forced_detach_closes_owned_frame_and_render_failure_removes_it_without_approval() {
    setup();
    for forced in [true, false] {
        let (chrome, adapter, backend) = backend(true);
        let approvals = Rc::new(Cell::new(0));
        let observed = approvals.clone();
        backend.on_should_close(Box::new(move || {
            observed.set(observed.get() + 1);
            false
        }));
        if forced {
            native_detach(chrome.native().addr());
        } else {
            FAIL_RENDER.set(true);
            assert_eq!(backend.reserve_frame(), Some(true));
            assert_eq!(
                backend.draw_before_commit(&gpui::Scene::default()),
                Some(false)
            );
        }
        drain();
        assert_eq!(approvals.get(), 0);
        assert!(CLOSED.with_borrow(|all| all.contains(&chrome.native().addr())));
        drop(backend);
        drop(adapter);
        drop(chrome);
    }
    assert_eq!(RELEASED.with_borrow(Vec::len), 2);
    engine::uninstall();
}

#[test]
fn a_pending_close_reply_cannot_close_the_reopened_utility() {
    setup();
    let (old, old_adapter, old_backend) = backend(true);
    old_backend.on_should_close(Box::new(|| true));
    request_close(&old);
    drop(old_backend);
    let (reopened, reopened_adapter, reopened_backend) = backend(true);
    assert_ne!(old.native(), reopened.native());
    drain();
    assert!(reopened.is_live());
    assert_eq!(CLOSED.with_borrow(Clone::clone), [old.native().addr()]);
    drop(old_adapter);
    drop(old);
    drop(reopened_backend);
    drop(reopened_adapter);
    drop(reopened);
    drain();
    assert_eq!(RELEASED.with_borrow(Vec::len), 2);
    engine::uninstall();
}

#[test]
fn accessibility_tree_updates_and_actions_roundtrip_through_chromium_adapter() {
    setup();
    let (chrome, adapter, backend) = backend(false);
    let activations = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let actions = Arc::new(std::sync::Mutex::new(
        Vec::<gpui::accesskit::ActionRequest>::new(),
    ));
    let act = activations.clone();
    let recorded = actions.clone();
    backend.a11y_init(gpui::A11yCallbacks {
        activation: Box::new(move || {
            act.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut root = gpui::accesskit::Node::new(gpui::accesskit::Role::Window);
            root.set_label("Bay");
            root.set_children(vec![gpui::accesskit::NodeId(55)]);
            let mut btn = gpui::accesskit::Node::new(gpui::accesskit::Role::Button);
            btn.set_label("Reload");
            btn.add_action(gpui::accesskit::Action::Click);
            btn.add_action(gpui::accesskit::Action::Focus);
            Some(gpui::accesskit::TreeUpdate {
                nodes: vec![
                    (gpui::accesskit::NodeId(0), root),
                    (gpui::accesskit::NodeId(55), btn),
                ],
                tree: Some(gpui::accesskit::Tree::new(gpui::accesskit::NodeId(0))),
                tree_id: gpui::accesskit::TreeId::ROOT,
                focus: gpui::accesskit::NodeId(55),
            })
        }),
        action: Box::new(move |req| recorded.lock().unwrap().push(req)),
        deactivation: Box::new(|| {}),
    });

    let delegate = NATIVE.with_borrow(|all| all[&chrome.native().addr()].delegate);
    let mut active_state = chrome.state();
    active_state.flags |= ffi::WINDOW_A11Y_ACTIVE;
    unsafe {
        delegate.state.unwrap()(delegate.context, ffi::WINDOW_EVENT_STATE, &active_state);
    }
    drain();

    assert_eq!(activations.load(std::sync::atomic::Ordering::SeqCst), 1);
    A11Y_TREES.with_borrow(|trees| {
        assert_eq!(trees.len(), 1);
        assert_eq!(trees[0].0, chrome.native().addr());
        let parsed: serde_json::Value = serde_json::from_str(&trees[0].1).unwrap();
        assert_eq!(parsed["root"], "0");
        assert_eq!(parsed["focus"], "55");
        assert_eq!(parsed["nodes"][1]["label"], "Reload");
    });

    for action_json in [
        r#"{"action":"click"}"#,
        r#"{"action":"focus"}"#,
        r#"{"action":"blur"}"#,
        r#"{"action":"setValue","value":"https://baybrowser.in"}"#,
    ] {
        unsafe {
            delegate.a11y_action.unwrap()(delegate.context, 55, ffi::Str::new(action_json));
        }
    }
    drain();
    let captured = actions.lock().unwrap();
    assert_eq!(captured.len(), 4);
    assert_eq!(captured[0].action, gpui::accesskit::Action::Click);
    assert_eq!(captured[1].action, gpui::accesskit::Action::Focus);
    assert_eq!(captured[2].action, gpui::accesskit::Action::Blur);
    assert_eq!(captured[3].action, gpui::accesskit::Action::SetValue);
    assert_eq!(
        captured[3].data,
        Some(gpui::accesskit::ActionData::Value(
            "https://baybrowser.in".into()
        ))
    );
    drop(captured);

    drop(backend);
    drop(adapter);
    drop(chrome);
    drain();
    engine::uninstall();
}

#[test]
fn a11y_tree_json_serialization_and_action_decoding_roundtrip() {
    let root_id = gpui::accesskit::NodeId(0);
    let button_id = gpui::accesskit::NodeId(0x9000_0000_0000_0042);
    let input_id = gpui::accesskit::NodeId(42);
    let switch_id = gpui::accesskit::NodeId(99);

    let mut root = gpui::accesskit::Node::new(gpui::accesskit::Role::Window);
    root.set_label("Bay Browser");
    root.set_children(vec![button_id, input_id, switch_id]);

    let mut button = gpui::accesskit::Node::new(gpui::accesskit::Role::Button);
    button.set_label("New Tab");
    button.set_description("Opens a new tab");
    button.set_bounds(gpui::accesskit::Rect {
        x0: 20.0,
        y0: 40.0,
        x1: 220.0,
        y1: 100.0,
    });
    button.add_action(gpui::accesskit::Action::Click);
    button.add_action(gpui::accesskit::Action::Focus);
    button.add_action(gpui::accesskit::Action::Blur);

    let mut input = gpui::accesskit::Node::new(gpui::accesskit::Role::PasswordInput);
    input.set_label("Passphrase");
    input.set_value("secret");
    input.set_placeholder("Enter passphrase");
    input.add_action(gpui::accesskit::Action::Focus);
    input.add_action(gpui::accesskit::Action::SetValue);

    let mut switch = gpui::accesskit::Node::new(gpui::accesskit::Role::Switch);
    switch.set_label("High Contrast");
    switch.set_toggled(gpui::accesskit::Toggled::True);
    switch.set_expanded(false);
    switch.set_selected(true);
    switch.set_disabled();

    let update = gpui::accesskit::TreeUpdate {
        nodes: vec![
            (root_id, root),
            (button_id, button),
            (input_id, input),
            (switch_id, switch),
        ],
        tree: Some(gpui::accesskit::Tree::new(root_id)),
        tree_id: gpui::accesskit::TreeId::ROOT,
        focus: button_id,
    };

    let json_text = gpui::serialize_a11y_tree_update(&update, 2.0);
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
        (
            r#"{"action":"click"}"#,
            gpui::accesskit::Action::Click,
            None,
        ),
        (
            r#"{"action":"focus"}"#,
            gpui::accesskit::Action::Focus,
            None,
        ),
        (r#"{"action":"blur"}"#, gpui::accesskit::Action::Blur, None),
        (
            r#"{"action":"setValue","value":"hello world"}"#,
            gpui::accesskit::Action::SetValue,
            Some(gpui::accesskit::ActionData::Value("hello world".into())),
        ),
    ] {
        let req = gpui::decode_a11y_action(button_id.0, raw).unwrap();
        assert_eq!(req.action, expected_action);
        assert_eq!(req.target_tree, gpui::accesskit::TreeId::ROOT);
        assert_eq!(req.target_node, button_id);
        assert_eq!(req.data, expected_data);
    }

    assert!(gpui::decode_a11y_action(1, r#"{"action":"setValue"}"#).is_none());
    assert!(gpui::decode_a11y_action(1, r#"{"action":"unknown"}"#).is_none());
    assert!(gpui::decode_a11y_action(1, "not-json").is_none());
}

#[path = "auxiliary_windows/loading_pill.rs"]
pub mod loading_pill;
