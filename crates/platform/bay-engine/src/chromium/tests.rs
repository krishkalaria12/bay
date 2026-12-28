use super::*;
use std::cell::Cell;

type Task = (ffi::TaskFn, *mut c_void);
type Pending = (ffi::ReplyFn, *mut c_void);
thread_local! {
    static TASKS: RefCell<Vec<Task>> = const { RefCell::new(Vec::new()) };
    static PRESERVED: Cell<bool> = const { Cell::new(false) };
    static UNMOUNTED: Cell<usize> = const { Cell::new(0) };
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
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
    if unsafe { method.to_string() } == "prepareTransfer" {
        PRESERVED.with(|p| p.set(true));
    }
    if unsafe { method.to_string() } == "later" {
        PENDING.with_borrow_mut(|slot| *slot = Some((done, context)));
    } else {
        unsafe { done(context, ffi::Str::new(r#"{"value":{"answer":42}}"#)) };
    }
}
fn setup() {
    uninstall();
    let mut api: ffi::HostApi = unsafe { std::mem::zeroed() };
    api.abi_version = ffi::ABI_VERSION;
    api.struct_size = size_of::<ffi::HostApi>() as u32;
    api.post_task = Some(post);
    api.service_invoke = Some(invoke);
    HOST.with_borrow_mut(|host| *host = Some(api));
}
fn drain(execute: bool) {
    loop {
        let tasks = TASKS.with_borrow_mut(std::mem::take);
        if tasks.is_empty() {
            break;
        }
        for (task, context) in tasks {
            unsafe { task(context, execute.into()) };
        }
    }
}
#[test]
fn async_calls_wait_for_a_host_task_and_ask_only_accepts_inline_replies() {
    setup();
    assert_eq!(
        services::ask("BayCEF", "inline", &serde_json::json!([])).unwrap()["answer"],
        42
    );
    assert_eq!(
        services::ask("BayCEF", "later", &serde_json::json!([])),
        Err("async_only".into())
    );
    let (done, context) = PENDING.with_borrow_mut(Option::take).unwrap();
    unsafe { done(context, ffi::Str::new(r#"{"value":true}"#)) };
    let count = Rc::new(Cell::new(0));
    let called = count.clone();
    services::call("BayCEF", "inline", &serde_json::json!([]), move |value| {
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
    services::emit("BayCEF".into(), "onTabStrip".into(), serde_json::json!({}));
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
            serde_json::json!({"kind":"visit", "profile":"default"}),
        ),
        (
            "bookmarks.changed",
            serde_json::json!({"kind":"add", "profile":"work"}),
        ),
        (
            "downloads.changed",
            serde_json::json!({"download":{"id":"d1"}}),
        ),
    ] {
        services::emit(
            "BayCEF".into(),
            "onEngineEvent".into(),
            serde_json::json!({"topic":topic, "payload":value.to_string()}),
        );
        drain(true);
        let events = events.borrow();
        let event = events.last().unwrap();
        assert_eq!(event.topic, topic);
        assert_eq!(event.payload, value);
    }
    for envelope in [
        serde_json::json!({"topic":"history.changed", "payload":"{"}),
        serde_json::json!({"topic":"history.changed"}),
        serde_json::json!({"payload":"{}"}),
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
    shell::emit_page(
        "tab".into(),
        "onReady".into(),
        r#"{"browserId":7,"tabId":7}"#.into(),
    );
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
    for bad in [
        "{}",
        r#"{"browserId":-1001,"tabId":0}"#,
        r#"{"browserId":7,"tabId":7.5}"#,
    ] {
        shell::emit_page("tab-7".into(), "onReady".into(), bad.into());
        drain(true);
        assert!(page.is_discarded());
        assert_eq!(events.borrow().len(), 2);
    }
    shell::emit_page(
        "tab-7".into(),
        "onReady".into(),
        r#"{"browserId":7,"tabId":7}"#.into(),
    );
    drain(true);
    assert!(!page.is_discarded());
    assert_eq!(events.borrow().len(), 3);
    drop(page);
    shell::emit_page(
        "tab-7".into(),
        "onReady".into(),
        r#"{"browserId":7,"tabId":7}"#.into(),
    );
    drain(true);
    assert_eq!(events.borrow().len(), 3);
    uninstall();
}

type CreatedWindowParams = (String, String, String, String, i32);
thread_local! {
    static WINDOW_DELEGATE: RefCell<Option<ffi::WindowDelegate>> = const { RefCell::new(None) };
    static WINDOW_PARAMS: RefCell<Option<CreatedWindowParams>> = const { RefCell::new(None) };
    static WINDOW_RELEASED: Cell<usize> = const { Cell::new(0) };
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
    WINDOW_RELEASED.with(|count| count.set(count.get() + 1));
}
#[test]
fn detached_handles_release_their_reference_after_the_host_table_is_uninstalled() {
    setup();
    WINDOW_RELEASED.with(|count| count.set(0));
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
    });
    let window = shell::ChromeWindow::make("w1", "", false, false).unwrap();
    let clone = window.clone();
    drop(window);
    drop(clone);
    assert_eq!(WINDOW_RELEASED.with(Cell::get), 0);
    uninstall();
    let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
    unsafe { delegate.detached.unwrap()(delegate.context) };
    assert_eq!(WINDOW_RELEASED.with(Cell::get), 1);
}

// Service parents use independent opaque handles so switching or reopening windows cannot
// accidentally pass when a request is routed to a different window.
type ServiceCall = (*mut ffi::Window, String, String, serde_json::Value);
thread_local! {
    static SERVICE_CALLS: RefCell<Vec<ServiceCall>> = const { RefCell::new(Vec::new()) };
    static SERVICE_WINDOWS: RefCell<Vec<(usize, ffi::WindowDelegate)>> = const { RefCell::new(Vec::new()) };
    static NEXT_SERVICE_WINDOW: Cell<usize> = const { Cell::new(100) };
}
unsafe extern "C" fn create_service_window(
    _: *mut c_void,
    _: *const ffi::WindowParams,
    delegate: *const ffi::WindowDelegate,
) -> *mut ffi::Window {
    let id = NEXT_SERVICE_WINDOW.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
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
fn setup_service_parents() {
    setup();
    SERVICE_CALLS.with_borrow_mut(Vec::clear);
    assert!(SERVICE_WINDOWS.with_borrow(Vec::is_empty));
    WINDOW_RELEASED.set(0);
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_service_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
        api.service_invoke = Some(record_parented_service);
    });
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
#[test]
#[should_panic(expected = "requires a window")]
fn a_picker_cannot_be_called_through_the_coordinator() {
    services::call(
        "BayCEF",
        "exportPasswords",
        &serde_json::json!([""]),
        |_| {},
    );
}

#[test]
fn ui_services_pass_the_originating_window_while_global_services_use_coordinator() {
    setup_service_parents();
    let origin = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    let other = shell::ChromeWindow::make("other", "", false, false).unwrap();
    let count = Rc::new(Cell::new(0));
    for (module, method, args) in [
        (
            "BayShell",
            "confirm",
            serde_json::json!([{"title":"Confirm"}]),
        ),
        (
            "BayShell",
            "prompt",
            serde_json::json!([{"title":"Prompt"}]),
        ),
        ("BayShell", "pickFiles", serde_json::json!([])),
        ("BaySharedFolders", "pick", serde_json::json!([])),
        ("BayExtensions", "chooseFolder", serde_json::json!([])),
        ("BayShell", "openTextFile", serde_json::json!([["csv"]])),
        ("BayShell", "saveTextFile", serde_json::json!(["x", "text"])),
        ("BayCEF", "exportPasswords", serde_json::json!([""])),
        ("BayApp", "checkForUpdates", serde_json::json!([])),
        ("BayApp", "installPendingUpdate", serde_json::json!([])),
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
    services::call("BaySync", "readPasswords", &serde_json::json!([""]), |_| {});
    services::ask("BayCEF", "systemState", &serde_json::json!([])).unwrap();
    SERVICE_CALLS.with_borrow(|calls| assert!(calls[10..].iter().all(|call| call.0.is_null())));
    assert_eq!(count.get(), 0);
    drain(true);
    assert_eq!(count.get(), 10);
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
        services::call_parented(
            parent,
            "BayShell",
            "pickFiles",
            &serde_json::json!([]),
            move |answer| {
                assert_eq!(answer, Err("parent window closed".into()));
                count.set(count.get() + 1);
            },
        );
    }
    assert!(SERVICE_CALLS.with_borrow(Vec::is_empty));
    drain(true);
    drain(true);
    assert_eq!(count.get(), 2);
    assert_eq!(WINDOW_RELEASED.get(), 1);
    uninstall();
}
#[test]
fn parent_close_cancels_pending_service_and_releases_callback_and_window_once() {
    setup_service_parents();
    let parent = shell::ChromeWindow::make("origin", "", false, false).unwrap();
    let count = Rc::new(Cell::new(0));
    let called = count.clone();
    let lifetime = Rc::new(());
    let captured = lifetime.clone();
    services::call_parented(
        Some(parent.clone()),
        "BayShell",
        "later",
        &serde_json::json!([]),
        move |answer| {
            assert_eq!(answer, Err("parent window closed".into()));
            called.set(called.get() + 1);
            drop(captured);
        },
    );
    detach_service_window(&parent);
    drop(parent);
    assert_eq!(WINDOW_RELEASED.get(), 0);
    // The native host takes the reply token before cancellation. A late completion finds no token.
    let (done, context) = PENDING.with_borrow_mut(Option::take).unwrap();
    unsafe {
        done(
            context,
            ffi::Str::new(r#"{"error":{"code":"cancelled","message":"Window closed"}}"#),
        )
    };
    assert!(PENDING.with_borrow(Option::is_none));
    assert_eq!(Rc::strong_count(&lifetime), 2);
    drain(true);
    drain(true);
    assert_eq!(count.get(), 1);
    assert_eq!(Rc::strong_count(&lifetime), 1);
    assert_eq!(WINDOW_RELEASED.get(), 1);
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
        &serde_json::json!([]),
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
    SERVICE_CALLS.with_borrow(|calls| {
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, native);
    });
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
        &serde_json::json!([]),
        move |_| {
            drop(captured);
            panic!("shutdown must discard the queued delivery");
        },
    );
    detach_service_window(&parent);
    drop(parent);
    drain(false);
    assert_eq!(Rc::strong_count(&lifetime), 1);
    assert_eq!(WINDOW_RELEASED.get(), 1);
    uninstall();
}

#[test]
fn private_window_creation_passes_the_original_page_handoff() {
    setup();
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
    });
    let window = shell::ChromeWindow::make_adopting(
        "target",
        "incognito:source",
        true,
        false,
        "tab-key",
        "bay-tab:offer",
    )
    .unwrap();
    let params = WINDOW_PARAMS.with_borrow_mut(Option::take).unwrap();
    assert_eq!(
        params,
        (
            "target".into(),
            "incognito:source".into(),
            "tab-key".into(),
            "bay-tab:offer".into(),
            1
        )
    );
    let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
    unsafe { delegate.detached.unwrap()(delegate.context) };
    drop(window);
    uninstall();
}

thread_local! {
    static DELAYED: Cell<Option<(ffi::MountFn, *mut c_void)>> = const { Cell::new(None) };
}
unsafe extern "C" fn delay_mount(
    _: *mut c_void,
    _: *mut ffi::Window,
    _: ffi::Str,
    reply: ffi::MountFn,
    context: *mut c_void,
) {
    DELAYED.set(Some((reply, context)));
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
        PRESERVED.with(Cell::get),
        "a failed adopted attachment must prepare its original page before unmount"
    );
    UNMOUNTED.with(|c| c.set(c.get() + 1));
    1
}
#[test]
fn failed_private_adoption_preserves_the_page_before_unmount_and_queues_recovery() {
    setup();
    PRESERVED.with(|p| p.set(false));
    UNMOUNTED.with(|c| c.set(0));
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
        api.page_mount = Some(delay_mount);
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
    page.attach(&window, 1, |_| {});
    page.detach();
    HOST.with_borrow_mut(|slot| slot.as_mut().unwrap().page_mount = Some(mount_reused));
    page.attach(&window, 2, |result| assert!(result.is_err()));
    let (reply, context) = DELAYED.take().unwrap();
    unsafe { reply(context, 0, 0, ffi::Str::new("old mount failed")) };
    assert_eq!(UNMOUNTED.with(Cell::get), 1);
    assert!(events.borrow().is_empty());
    drain(true);
    assert_eq!(*events.borrow(), [(42, "mountFailed".into())]);
    assert_eq!(window.pending_mounts(), 0);
    drop(page);
    let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
    unsafe { delegate.detached.unwrap()(delegate.context) };
    drop(window);
    uninstall();
}

thread_local! {
    static MOUNTED: RefCell<Vec<serde_json::Value>> = const { RefCell::new(Vec::new()) };
}
unsafe extern "C" fn mount_without_adoption(
    _: *mut c_void,
    _: *mut ffi::Window,
    props: ffi::Str,
    reply: ffi::MountFn,
    context: *mut c_void,
) {
    let props: serde_json::Value =
        serde_json::from_str(&unsafe { props.to_string() }).expect("mount props");
    let adopting = props.get("adoptId").is_some();
    MOUNTED.with_borrow_mut(|all| all.push(props));
    if adopting {
        unsafe { reply(context, 0, 0, ffi::Str::new("Unknown token")) };
    } else {
        unsafe { reply(context, 9, 0, ffi::Str::new("")) };
    }
}
unsafe extern "C" fn accept_attachment(_: *mut c_void, _: *mut ffi::Window, _: u64, _: u64) -> i32 {
    1
}
unsafe extern "C" fn accept_unmount(_: *mut c_void, _: *mut ffi::Window, _: u64) -> i32 {
    1
}
#[test]
fn a_page_whose_adoption_is_gone_loads_its_address() {
    setup();
    MOUNTED.with_borrow_mut(Vec::clear);
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
        api.page_mount = Some(mount_without_adoption);
        api.page_attach = Some(accept_attachment);
        api.page_detach = Some(accept_unmount);
        api.page_unmount = Some(accept_unmount);
    });
    let window = shell::ChromeWindow::make("target", "", false, false).unwrap();
    let page = shell::PageView::new(
        43,
        false,
        "",
        Some("https://example.test/"),
        Some("restore:tab"),
        "tab",
        false,
    )
    .unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let output = events.clone();
    shell::on_page_event(move |token, name, _| output.borrow_mut().push((token, name.to_owned())));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let answered = answers.clone();
    page.attach(&window, 1, move |result| {
        answered.borrow_mut().push(result);
    });
    assert_eq!(*answers.borrow(), [Ok(())]);
    assert_eq!(window.pending_mounts(), 0);
    MOUNTED.with_borrow(|all| {
        assert_eq!(all.len(), 2);
        assert_eq!(all[1]["url"], "https://example.test/");
    });
    drain(true);
    assert_eq!(*events.borrow(), [(43, "adoptionLost".into())]);
    drop(page);
    let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
    unsafe { delegate.detached.unwrap()(delegate.context) };
    drop(window);
    uninstall();
}

#[derive(Debug, PartialEq)]
struct AuxiliaryParams {
    kind: u32,
    title: String,
    size: [f64; 2],
    minimum: [f64; 2],
    has_origin: i32,
}
thread_local! {
    static AUXILIARY_PARAMS: RefCell<Option<AuxiliaryParams>> = const { RefCell::new(None) };
    static SHOW_FLAGS: Cell<u32> = const { Cell::new(0) };
}
unsafe extern "C" fn create_auxiliary(
    context: *mut c_void,
    params: *const ffi::WindowParams,
    delegate: *const ffi::WindowDelegate,
) -> *mut ffi::Window {
    let value = unsafe { &*params };
    assert_eq!(value.struct_size, 168);
    assert_eq!(value.incognito, 0);
    assert_eq!(value.small, 0);
    assert_eq!(value.has_frame, 1);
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
    SHOW_FLAGS.with(|value| value.set(flags));
}
#[test]
fn auxiliary_creation_preserves_native_options_and_waits_for_first_frame() {
    setup();
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_auxiliary);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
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
                has_origin: 0,
            }
        );
        window.show(focus);
        assert_eq!(
            SHOW_FLAGS.with(Cell::get),
            ffi::SHOW_AFTER_FIRST_FRAME | if focus { ffi::SHOW_FOCUS } else { 0 }
        );
        let delegate = WINDOW_DELEGATE.with_borrow_mut(Option::take).unwrap();
        unsafe { delegate.detached.unwrap()(delegate.context) };
        drop(window);
    }
    uninstall();
}

#[derive(Default)]
struct CloseListener(Cell<usize>);
impl shell::WindowListener for CloseListener {
    fn state(&self, _: ffi::WindowState) {}
    fn close_requested(&self) {
        self.0.set(self.0.get() + 1);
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
}
#[test]
fn utility_events_bypass_browser_store_but_browser_close_keeps_its_route() {
    setup();
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
    });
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
        let listener = Rc::new(CloseListener::default());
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
        assert_eq!(listener.0.get(), usize::from(auxiliary));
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

thread_local! {
    static A11Y_TREE_SNAPSHOTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
unsafe extern "C" fn record_a11y_tree(_: *mut c_void, _: *mut ffi::Window, json: ffi::Str) {
    A11Y_TREE_SNAPSHOTS.with_borrow_mut(|all| all.push(unsafe { json.to_string() }));
}
#[derive(Default)]
struct A11yListener(RefCell<Vec<(u64, String)>>);
impl shell::WindowListener for A11yListener {
    fn state(&self, _: ffi::WindowState) {}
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
        self.0.borrow_mut().push((node_id, action_json));
    }
}
#[test]
fn a11y_abi_forwards_tree_updates_and_actions() {
    setup();
    A11Y_TREE_SNAPSHOTS.with_borrow_mut(Vec::clear);
    HOST.with_borrow_mut(|slot| {
        let api = slot.as_mut().unwrap();
        api.window_create = Some(create_window);
        api.window_get_state = Some(window_state);
        api.window_release = Some(release_window);
        api.window_set_a11y_tree = Some(record_a11y_tree);
    });
    let window = shell::ChromeWindow::make("a11y", "", false, false).unwrap();
    let listener = Rc::new(A11yListener::default());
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
        *listener.0.borrow(),
        vec![(42, r#"{"action":"click"}"#.to_owned())]
    );
    unsafe { delegate.detached.unwrap()(delegate.context) };
    drop(window);
    uninstall();
}
