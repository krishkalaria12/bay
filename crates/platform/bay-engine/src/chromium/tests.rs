use super::*;
use serde_json::json;
use std::cell::Cell;

type Task = (ffi::TaskFn, *mut c_void);
type Pending = (ffi::ReplyFn, *mut c_void);
type CreatedWindowParams = (String, String, String, String, i32);
type ServiceCall = (*mut ffi::Window, String, String, serde_json::Value);

#[derive(Debug, PartialEq)]
struct AuxiliaryParams {
    kind: u32,
    title: String,
    size: [f64; 2],
    minimum: [f64; 2],
    has_origin: i32,
}

thread_local! {
    static TASKS: RefCell<Vec<Task>> = const { RefCell::new(Vec::new()) };
    static PRESERVED: Cell<bool> = const { Cell::new(false) };
    static UNMOUNTED: Cell<usize> = const { Cell::new(0) };
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
    static WINDOW_DELEGATE: RefCell<Option<ffi::WindowDelegate>> = const { RefCell::new(None) };
    static WINDOW_PARAMS: RefCell<Option<CreatedWindowParams>> = const { RefCell::new(None) };
    static WINDOW_RELEASED: Cell<usize> = const { Cell::new(0) };
    static SERVICE_CALLS: RefCell<Vec<ServiceCall>> = const { RefCell::new(Vec::new()) };
    static SERVICE_WINDOWS: RefCell<Vec<(usize, ffi::WindowDelegate)>> = const { RefCell::new(Vec::new()) };
    static NEXT_SERVICE_WINDOW: Cell<usize> = const { Cell::new(100) };
    static AUXILIARY_PARAMS: RefCell<Option<AuxiliaryParams>> = const { RefCell::new(None) };
    static SHOW_FLAGS: Cell<u32> = const { Cell::new(0) };
    static A11Y_TREE_SNAPSHOTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn post(_: *mut c_void, task: ffi::TaskFn, context: *mut c_void) {
    TASKS.with_borrow_mut(|tasks| tasks.push((task, context)));
}
unsafe extern "C" fn invoke(
    _: *mut c_void,
    _: *mut ffi::Window,
    _: ffi::Str,
    method: ffi::Str,
    _: ffi::Str,
    done: ffi::ReplyFn,
    context: *mut c_void,
) {
    match unsafe { method.to_string() }.as_str() {
        "prepareTransfer" => {
            PRESERVED.set(true);
            unsafe { done(context, ffi::Str::new(r#"{"value":{"answer":42}}"#)) };
        }
        "later" => PENDING.with_borrow_mut(|slot| *slot = Some((done, context))),
        _ => unsafe { done(context, ffi::Str::new(r#"{"value":{"answer":42}}"#)) },
    }
}
unsafe extern "C" fn create_window(
    _: *mut c_void,
    params: *const ffi::WindowParams,
    delegate: *const ffi::WindowDelegate,
) -> *mut ffi::Window {
    let params = unsafe { *params };
    assert_eq!(params.struct_size, size_of::<ffi::WindowParams>() as u32);
    WINDOW_PARAMS.with_borrow_mut(|slot| {
        *slot = Some(unsafe {
            (
                params.id.to_string(),
                params.profile.to_string(),
                params.handoff_key.to_string(),
                params.adopt_id.to_string(),
                params.incognito,
            )
        })
    });
    WINDOW_DELEGATE.with_borrow_mut(|slot| *slot = Some(unsafe { *delegate }));
    std::ptr::NonNull::<ffi::Window>::dangling().as_ptr()
}
unsafe extern "C" fn window_state(
    _: *mut c_void,
    _: *mut ffi::Window,
    state: *mut ffi::WindowState,
) -> i32 {
    unsafe {
        assert_eq!((*state).struct_size, size_of::<ffi::WindowState>() as u32);
        (*state).content_width = 640.;
        (*state).content_height = 480.;
        (*state).scale_factor = 1.;
    }
    1
}
unsafe extern "C" fn release_window(_: *mut c_void, _: *mut ffi::Window) {
    WINDOW_RELEASED.set(WINDOW_RELEASED.get() + 1);
}
unsafe extern "C" fn create_service_window(
    _: *mut c_void,
    _: *const ffi::WindowParams,
    delegate: *const ffi::WindowDelegate,
) -> *mut ffi::Window {
    let id = NEXT_SERVICE_WINDOW.replace(NEXT_SERVICE_WINDOW.get() + 1);
    SERVICE_WINDOWS.with_borrow_mut(|windows| windows.push((id, unsafe { *delegate })));
    std::ptr::without_provenance_mut(id)
}
unsafe extern "C" fn record_parented_service(
    host: *mut c_void,
    window: *mut ffi::Window,
    module: ffi::Str,
    method: ffi::Str,
    args: ffi::Str,
    done: ffi::ReplyFn,
    context: *mut c_void,
) {
    SERVICE_CALLS.with_borrow_mut(|calls| {
        calls.push((
            window,
            unsafe { module.to_string() },
            unsafe { method.to_string() },
            serde_json::from_str(&unsafe { args.to_string() }).unwrap(),
        ));
    });
    unsafe { invoke(host, window, module, method, args, done, context) };
}
unsafe extern "C" fn mount_reused(
    _: *mut c_void,
    _: *mut ffi::Window,
    _: ffi::Str,
    reply: ffi::MountFn,
    context: *mut c_void,
) {
    unsafe { reply(context, 7, 1, ffi::Str::new("")) };
}
unsafe extern "C" fn reject_attachment(_: *mut c_void, _: *mut ffi::Window, _: u64, _: u64) -> i32 {
    0
}
unsafe extern "C" fn unmount_preserved(_: *mut c_void, _: *mut ffi::Window, lease: u64) -> i32 {
    assert_eq!(lease, 7);
    assert!(
        PRESERVED.get(),
        "a failed adopted attachment must prepare its original page before unmount"
    );
    UNMOUNTED.set(UNMOUNTED.get() + 1);
    1
}
unsafe extern "C" fn create_auxiliary(
    context: *mut c_void,
    params: *const ffi::WindowParams,
    delegate: *const ffi::WindowDelegate,
) -> *mut ffi::Window {
    let value = unsafe { &*params };
    assert_eq!(value.struct_size, 168);
    assert_eq!((value.incognito, value.small, value.has_frame), (0, 0, 1));
    assert!(unsafe { value.handoff_key.to_string() }.is_empty());
    assert!(unsafe { value.adopt_id.to_string() }.is_empty());
    AUXILIARY_PARAMS.with_borrow_mut(|slot| {
        *slot = Some(AuxiliaryParams {
            kind: value.kind,
            title: unsafe { value.title.to_string() },
            size: [value.frame.width, value.frame.height],
            minimum: [value.min_width, value.min_height],
            has_origin: value.frame.has_origin,
        });
    });
    unsafe { create_window(context, params, delegate) }
}
unsafe extern "C" fn show_auxiliary(_: *mut c_void, _: *mut ffi::Window, flags: u32) {
    SHOW_FLAGS.set(flags);
}
unsafe extern "C" fn record_a11y_tree(_: *mut c_void, _: *mut ffi::Window, json: ffi::Str) {
    A11Y_TREE_SNAPSHOTS.with_borrow_mut(|all| all.push(unsafe { json.to_string() }));
}

fn setup_with(configure: impl FnOnce(&mut ffi::HostApi)) {
    uninstall();
    let mut api: ffi::HostApi = unsafe { std::mem::zeroed() };
    api.abi_version = ffi::ABI_VERSION;
    api.struct_size = size_of::<ffi::HostApi>() as u32;
    api.post_task = Some(post);
    api.service_invoke = Some(invoke);
    configure(&mut api);
    HOST.with_borrow_mut(|host| *host = Some(api));
}
fn setup() {
    setup_with(|_| {});
}
fn setup_windows(configure: impl FnOnce(&mut ffi::HostApi)) {
    setup_with(|api| {
        api.window_create = Some(create_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
        configure(api);
    });
}
fn setup_service_parents() {
    SERVICE_CALLS.with_borrow_mut(Vec::clear);
    assert!(SERVICE_WINDOWS.with_borrow(Vec::is_empty));
    WINDOW_RELEASED.set(0);
    setup_windows(|api| {
        api.window_create = Some(create_service_window);
        api.service_invoke = Some(record_parented_service);
    });
}
fn detach_window() {
    let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
    unsafe { delegate.detached.unwrap()(delegate.context) };
}
fn detach_service_window(window: &shell::ChromeWindow) {
    let delegate = SERVICE_WINDOWS.with_borrow_mut(|windows| {
        let index = windows
            .iter()
            .position(|(id, _)| *id == window.native().addr())
            .unwrap();
        windows.remove(index).1
    });
    unsafe { delegate.detached.unwrap()(delegate.context) };
}
fn drain(execute: bool) {
    while let tasks = TASKS.with_borrow_mut(std::mem::take)
        && !tasks.is_empty()
    {
        for (task, context) in tasks {
            unsafe { task(context, execute.into()) };
        }
    }
}

#[derive(Default)]
struct TestListener {
    closes: Cell<usize>,
    a11y: RefCell<Vec<(u64, String)>>,
}
impl shell::WindowListener for TestListener {
    fn state(&self, _: ffi::WindowState) {}
    fn close_requested(&self) {
        self.closes.set(self.closes.get() + 1);
    }
    fn frame(&self) {}
    fn frame_ready(&self) {}
    fn hit_test(&self, _: f32, _: f32) -> Option<u64> {
        None
    }
    fn focused(&self, _: u64) {}
    fn pointer(&self, _: ffi::PointerEvent) {}
    fn page_pointer(&self, _: ffi::PointerEvent, _: u64) {}
    fn wheel(&self, _: ffi::WheelEvent) {}
    fn key(&self, _: shell::KeyEvent, _: Option<u64>) {}
    fn dispatch_key(&self, _: shell::KeyEvent, _: u64) {}
    fn composition(&self, _: String, _: Option<std::ops::Range<usize>>) {}
    fn commit(&self, _: String) {}
    fn detached(&self) {}
    fn ime_edit(&self, _: shell::ImeEdit) {}
    fn a11y_action(&self, node_id: u64, action_json: String) {
        self.a11y.borrow_mut().push((node_id, action_json));
    }
}

#[test]
fn async_calls_wait_for_a_host_task_and_ask_only_accepts_inline_replies() {
    setup();
    assert_eq!(
        services::ask("BayCEF", "inline", &json!([])).unwrap()["answer"],
        42
    );
    assert_eq!(
        services::ask("BayCEF", "later", &json!([])),
        Err("async_only".into())
    );
    let (done, context) = PENDING.with_borrow_mut(Option::take).unwrap();
    unsafe { done(context, ffi::Str::new(r#"{"value":true}"#)) };
    let count = Rc::new(Cell::new(0));
    let called = count.clone();
    services::call("BayCEF", "inline", &json!([]), move |value| {
        if value.is_ok() {
            called.set(called.get() + 1);
        }
    });
    assert_eq!(count.get(), 0);
    drain(true);
    assert_eq!(count.get(), 1);
    uninstall();
}

#[test]
fn shutdown_drops_queued_callback_contexts_without_executing_them() {
    setup();
    let lifetime = Rc::new(());
    let context = lifetime.clone();
    defer(move || drop(context));
    assert_eq!(Rc::strong_count(&lifetime), 2);
    drain(false);
    assert_eq!(Rc::strong_count(&lifetime), 1);
    uninstall();
}

#[test]
fn subscriptions_fan_out_and_can_subscribe_again_during_delivery() {
    setup();
    let count = Rc::new(Cell::new(0));
    for _ in 0..2 {
        let count = count.clone();
        services::subscribe("BayCEF", move |_, _| {
            count.set(count.get() + 1);
            services::subscribe("BayCEF", |_, _| {});
        });
    }
    services::emit("BayCEF".into(), "onTabStrip".into(), json!({}));
    assert_eq!(count.get(), 0);
    drain(true);
    assert_eq!(count.get(), 2);
    uninstall();
}

#[test]
fn engine_events_decode_host_sessions_nested_json_before_delivery() {
    setup();
    let events = Rc::new(RefCell::new(Vec::new()));
    let heard = events.clone();
    ENGINE_SINK.with_borrow_mut(|slot| {
        *slot = Some(Rc::new(move |event| heard.borrow_mut().push(event)));
    });
    for (topic, value) in [
        (
            "history.changed",
            json!({"kind":"visit", "profile":"default"}),
        ),
        ("bookmarks.changed", json!({"kind":"add", "profile":"work"})),
        ("downloads.changed", json!({"download":{"id":"d1"}})),
    ] {
        services::emit(
            "BayCEF".into(),
            "onEngineEvent".into(),
            json!({"topic":topic, "payload":value.to_string()}),
        );
        drain(true);
        let events = events.borrow();
        let event = events.last().unwrap();
        assert_eq!((event.topic.as_str(), &event.payload), (topic, &value));
    }
    for envelope in [
        json!({"topic":"history.changed", "payload":"{"}),
        json!({"topic":"history.changed"}),
        json!({"payload":"{}"}),
    ] {
        services::emit("BayCEF".into(), "onEngineEvent".into(), envelope);
    }
    drain(true);
    assert_eq!(events.borrow().len(), 3);
    uninstall();
}

#[test]
fn startup_rejects_short_or_different_version_tables_before_reading_functions() {
    #[repr(C)]
    struct Prefix {
        version: u32,
        size: u32,
    }
    let params = ffi::StartParams {
        struct_size: size_of::<ffi::StartParams>() as u32,
        document_root: ffi::Str::new("/test/documents"),
        args: std::ptr::null(),
        arg_count: 0,
        user_data_root: ffi::Str::new("/test/user-data"),
    };
    for prefix in [
        Prefix {
            version: 2,
            size: 8,
        },
        Prefix {
            version: 1,
            size: 8,
        },
    ] {
        assert!(unsafe { install((&prefix as *const Prefix).cast(), &params) }.is_err());
    }
}

#[test]
fn malformed_service_envelopes_never_succeed() {
    for json in [
        "{",
        "null",
        "{}",
        r#"{"error":{"code":"cancelled","message":"window closed"}}"#,
    ] {
        assert!(services::decode(json).is_err());
    }
}

#[test]
fn queued_page_events_never_retarget_a_replacement_view_with_the_same_key() {
    setup();
    let original =
        shell::PageView::new(7, false, "", Some("about:blank"), None, "tab", false).unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let heard = events.clone();
    shell::on_page_event(move |token, name, _| heard.borrow_mut().push((token, name.to_owned())));
    shell::emit_page("tab".into(), "onWindowClose".into(), "{}".into());
    shell::emit_page("tab".into(), "onDiscarded".into(), "{}".into());
    let replacement =
        shell::PageView::new(8, false, "", Some("about:blank"), None, "tab", false).unwrap();
    drop(original);
    drain(true);
    assert!(events.borrow().is_empty());
    assert!(!replacement.is_discarded());
    shell::emit_page("tab".into(), "onReady".into(), "{}".into());
    drain(true);
    assert_eq!(*events.borrow(), [(8, "ready".into())]);
    drop(replacement);
    uninstall();
}

#[test]
fn page_facts_use_shared_event_names_and_ignore_a_released_page() {
    setup();
    let page =
        shell::PageView::new(7, false, "", Some("about:blank"), None, "tab-7", false).unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let heard = events.clone();
    shell::on_page_event(move |token, name, _| heard.borrow_mut().push((token, name.to_owned())));
    shell::emit_page("tab-7".into(), "onNavigationChange".into(), "{}".into());
    shell::emit_page("tab-7".into(), "onDiscarded".into(), "{}".into());
    drain(true);
    assert!(page.is_discarded());
    assert_eq!(
        *events.borrow(),
        vec![(7, "navigation".into()), (7, "discarded".into())]
    );
    drop(page);
    shell::emit_page("tab-7".into(), "onReady".into(), "{}".into());
    drain(true);
    assert_eq!(events.borrow().len(), 2);
    uninstall();
}

#[test]
fn detached_handles_release_their_reference_after_the_host_table_is_uninstalled() {
    WINDOW_RELEASED.set(0);
    setup_windows(|_| {});
    let window = shell::ChromeWindow::make("w1", "", false, false).unwrap();
    let clone = window.clone();
    drop((window, clone));
    assert_eq!(WINDOW_RELEASED.get(), 0);
    uninstall();
    detach_window();
    assert_eq!(WINDOW_RELEASED.get(), 1);
}

#[test]
fn ui_services_pass_the_originating_window_while_global_services_use_coordinator() {
    setup_service_parents();
    let origin = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    let other = shell::ChromeWindow::make("other", "", false, false).unwrap();
    let count = Rc::new(Cell::new(0));
    for (module, method, args) in [
        ("BayShell", "confirm", json!([{"title":"Confirm"}])),
        ("BayShell", "prompt", json!([{"title":"Prompt"}])),
        ("BayShell", "pickFiles", json!([])),
        ("BaySharedFolders", "pick", json!([])),
        ("BayExtensions", "chooseFolder", json!([])),
        ("BayShell", "openTextFile", json!([["csv"]])),
    ] {
        let count = count.clone();
        services::call_parented(Some(origin.clone()), module, method, &args, move |answer| {
            assert!(answer.is_ok());
            count.set(count.get() + 1);
        });
        SERVICE_CALLS.with_borrow(|calls| {
            let call = calls.last().unwrap();
            assert_eq!(call, &(origin.native(), module.into(), method.into(), args));
            assert_ne!(call.0, other.native());
        });
    }
    services::call("BaySync", "readPasswords", &json!([""]), |_| {});
    services::ask("BayCEF", "systemState", &json!([])).unwrap();
    SERVICE_CALLS.with_borrow(|calls| assert!(calls[6..].iter().all(|call| call.0.is_null())));
    assert_eq!(count.get(), 0);
    drain(true);
    assert_eq!(count.get(), 6);
    detach_service_window(&origin);
    detach_service_window(&other);
    drop((origin, other));
    assert_eq!(WINDOW_RELEASED.get(), 2);
    uninstall();
}

#[test]
fn missing_or_detached_service_parent_cancels_once_without_invoking_coordinator() {
    setup_service_parents();
    let parent = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    detach_service_window(&parent);
    let count = Rc::new(Cell::new(0));
    for parent in [None, Some(parent)] {
        let count = count.clone();
        services::call_parented(parent, "BayShell", "pickFiles", &json!([]), move |answer| {
            assert_eq!(answer, Err("parent window closed".into()));
            count.set(count.get() + 1);
        });
    }
    assert!(SERVICE_CALLS.with_borrow(Vec::is_empty));
    drain(true);
    drain(true);
    assert_eq!((count.get(), WINDOW_RELEASED.get()), (2, 1));
    uninstall();
}

#[test]
fn parent_close_cancels_pending_service_and_releases_callback_and_window_once() {
    setup_service_parents();
    let parent = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    let (count, lifetime) = (Rc::new(Cell::new(0)), Rc::new(()));
    let (called, captured) = (count.clone(), lifetime.clone());
    services::call_parented(
        Some(parent.clone()),
        "BayShell",
        "later",
        &json!([]),
        move |answer| {
            assert_eq!(answer, Err("parent window closed".into()));
            called.set(called.get() + 1);
            drop(captured);
        },
    );
    detach_service_window(&parent);
    drop(parent);
    assert_eq!(WINDOW_RELEASED.get(), 0);
    let (done, context) = PENDING.with_borrow_mut(Option::take).unwrap();
    unsafe {
        done(
            context,
            ffi::Str::new(r#"{"error":{"code":"cancelled","message":"Window closed"}}"#),
        );
    }
    assert!(PENDING.with_borrow(Option::is_none));
    assert_eq!(Rc::strong_count(&lifetime), 2);
    drain(true);
    drain(true);
    assert_eq!(
        (
            count.get(),
            Rc::strong_count(&lifetime),
            WINDOW_RELEASED.get()
        ),
        (1, 1, 1)
    );
    uninstall();
}

#[test]
fn successful_reply_queued_before_parent_closure_cannot_retarget_reopened_window() {
    setup_service_parents();
    let parent = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    let native = parent.native();
    let result = Rc::new(RefCell::new(None));
    let answer = result.clone();
    services::call_parented(
        Some(parent.clone()),
        "BayShell",
        "prompt",
        &json!([]),
        move |value| {
            *answer.borrow_mut() = Some(value);
        },
    );
    detach_service_window(&parent);
    drop(parent);
    let replacement = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    assert_ne!(native, replacement.native());
    drain(true);
    assert_eq!(*result.borrow(), Some(Err("parent window closed".into())));
    SERVICE_CALLS.with_borrow(|calls| assert_eq!((calls.len(), calls[0].0), (1, native)));
    detach_service_window(&replacement);
    drop(replacement);
    assert_eq!(WINDOW_RELEASED.get(), 2);
    uninstall();
}

#[test]
fn discarded_parented_delivery_releases_captured_callback_and_native_parent() {
    setup_service_parents();
    let parent = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    let lifetime = Rc::new(());
    let captured = lifetime.clone();
    services::call_parented(
        Some(parent.clone()),
        "BayShell",
        "prompt",
        &json!([]),
        move |_| {
            drop(captured);
            panic!("shutdown must discard the queued delivery");
        },
    );
    detach_service_window(&parent);
    drop(parent);
    drain(false);
    assert_eq!((Rc::strong_count(&lifetime), WINDOW_RELEASED.get()), (1, 1));
    uninstall();
}

#[test]
fn private_window_creation_passes_the_original_page_handoff() {
    setup_windows(|_| {});
    let window = shell::ChromeWindow::make_adopting(
        "target",
        "incognito:source",
        true,
        false,
        "tab-key",
        "bay-tab:offer",
    )
    .unwrap();
    assert_eq!(
        WINDOW_PARAMS.with_borrow_mut(Option::take).unwrap(),
        (
            "target".into(),
            "incognito:source".into(),
            "tab-key".into(),
            "bay-tab:offer".into(),
            1
        )
    );
    detach_window();
    drop(window);
    uninstall();
}

#[test]
fn failed_private_adoption_preserves_the_page_before_unmount_and_queues_recovery() {
    PRESERVED.set(false);
    UNMOUNTED.set(0);
    setup_windows(|api| {
        api.page_mount = Some(mount_reused);
        api.page_attach = Some(reject_attachment);
        api.page_unmount = Some(unmount_preserved);
    });
    let window = shell::ChromeWindow::make("target", "incognito:source", true, false).unwrap();
    let page = shell::PageView::new(
        42,
        false,
        "incognito:source",
        Some("https://example.test/post"),
        Some("bay-tab:post"),
        "original-tab",
        false,
    )
    .unwrap();
    page.recover_failed_mount(true);
    let events = Rc::new(RefCell::new(Vec::new()));
    let output = events.clone();
    shell::on_page_event(move |token, name, _| output.borrow_mut().push((token, name.to_owned())));
    page.attach(&window, 1, |result| assert!(result.is_err()));
    assert_eq!(UNMOUNTED.get(), 1);
    assert!(events.borrow().is_empty());
    drain(true);
    assert_eq!(*events.borrow(), [(42, "mountFailed".into())]);
    assert_eq!(window.pending_mounts(), 0);
    drop(page);
    detach_window();
    drop(window);
    uninstall();
}

#[test]
fn auxiliary_creation_preserves_native_options_and_waits_for_first_frame() {
    setup_windows(|api| {
        api.window_create = Some(create_auxiliary);
        api.window_show = Some(show_auxiliary);
    });
    for (kind, title, size, minimum, focus) in [
        (
            shell::AuxiliaryWindowKind::Settings,
            "Settings",
            [820., 640.],
            [720., 480.],
            true,
        ),
        (
            shell::AuxiliaryWindowKind::Import,
            "Import from Another Browser",
            [640., 600.],
            [640., 600.],
            false,
        ),
    ] {
        let window =
            shell::ChromeWindow::make_auxiliary("utility", kind, title, size, minimum).unwrap();
        assert!(window.is_auxiliary());
        assert_eq!(
            AUXILIARY_PARAMS.with_borrow_mut(Option::take).unwrap(),
            AuxiliaryParams {
                kind: kind as u32,
                title: title.into(),
                size,
                minimum,
                has_origin: 0
            }
        );
        window.show(focus);
        assert_eq!(
            SHOW_FLAGS.get(),
            ffi::SHOW_AFTER_FIRST_FRAME | if focus { ffi::SHOW_FOCUS } else { 0 }
        );
        detach_window();
        drop(window);
    }
    uninstall();
}

#[test]
fn utility_events_bypass_browser_store_but_browser_close_keeps_its_route() {
    setup_windows(|_| {});
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = events.clone();
    shell::on_window_event(move |event| recorded.borrow_mut().push(event));
    for auxiliary in [true, false] {
        let window = if auxiliary {
            shell::ChromeWindow::make_auxiliary(
                "settings",
                shell::AuxiliaryWindowKind::Settings,
                "Settings",
                [820., 640.],
                [720., 480.],
            )
            .unwrap()
        } else {
            shell::ChromeWindow::make("browser", "", true, false).unwrap()
        };
        let listener = Rc::new(TestListener::default());
        window.set_listener(listener.clone());
        let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
        let state = window.state();
        unsafe {
            delegate.state.unwrap()(
                delegate.context,
                ffi::WINDOW_EVENT_FOCUS
                    | ffi::WINDOW_EVENT_FRAME
                    | ffi::WINDOW_EVENT_CLOSE_REQUEST
                    | ffi::WINDOW_EVENT_CLOSED,
                &state,
            );
        }
        drain(true);
        assert_eq!(listener.closes.get(), usize::from(auxiliary));
        if auxiliary {
            assert!(events.borrow().is_empty());
        } else {
            let events = events.borrow();
            assert_eq!(events.len(), 4);
            assert!(events.iter().all(|event| event.window_id == "browser"));
            assert!(
                events
                    .iter()
                    .any(|event| event.kind == crate::host::WindowEventKind::CloseRequest)
            );
        }
        unsafe { delegate.detached.unwrap()(delegate.context) };
        drop(window);
    }
    uninstall();
}

#[test]
fn a11y_abi_forwards_tree_updates_and_actions() {
    A11Y_TREE_SNAPSHOTS.with_borrow_mut(Vec::clear);
    setup_windows(|api| api.window_set_a11y_tree = Some(record_a11y_tree));
    let window = shell::ChromeWindow::make("a11y", "", false, false).unwrap();
    let listener = Rc::new(TestListener::default());
    window.set_listener(listener.clone());
    window.set_a11y_tree(r#"{"root":"0","focus":"1","nodes":[]}"#);
    assert_eq!(
        A11Y_TREE_SNAPSHOTS.with_borrow(Clone::clone),
        vec![r#"{"root":"0","focus":"1","nodes":[]}"#.to_owned()]
    );
    let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
    unsafe {
        delegate.a11y_action.unwrap()(delegate.context, 42, ffi::Str::new(r#"{"action":"click"}"#));
    }
    assert_eq!(
        *listener.a11y.borrow(),
        vec![(42, r#"{"action":"click"}"#.to_owned())]
    );
    unsafe { delegate.detached.unwrap()(delegate.context) };
    drop(window);
    uninstall();
}
