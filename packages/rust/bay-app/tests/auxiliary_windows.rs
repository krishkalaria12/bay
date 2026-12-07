//! Exercise the production adapter with mock native frames and a CPU-only renderer.
#![cfg(feature = "chromium-host-tests")]
#![allow(dead_code)]

#[path = "../src/platform/chromium/host.rs"]
mod adapter;
#[path = "../src/platform/hosted.rs"]
pub mod hosted;
mod platform {
    pub(crate) use crate::hosted;
}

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
    engine::uninstall();
    NATIVE.with_borrow_mut(HashMap::clear);
    CLOSED.with_borrow_mut(Vec::clear);
    RELEASED.with_borrow_mut(Vec::clear);
    FAIL_RENDER.set(false);
    let api = ffi::HostApi {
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
    };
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
