use super::*;
use std::cell::Cell;

type Task = (ffi::TaskFn, *mut c_void);
type Pending = (ffi::ReplyFn, *mut c_void);
thread_local! {
    static TASKS: RefCell<Vec<Task>> = const { RefCell::new(Vec::new()) };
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

thread_local! {
    static WINDOW_DELEGATE: RefCell<Option<ffi::WindowDelegate>> = const { RefCell::new(None) };
    static WINDOW_RELEASED: Cell<usize> = const { Cell::new(0) };
}
unsafe extern "C" fn create_window(
    _: *mut c_void,
    _: *const ffi::WindowParams,
    delegate: *const ffi::WindowDelegate,
) -> *mut ffi::Window {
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
