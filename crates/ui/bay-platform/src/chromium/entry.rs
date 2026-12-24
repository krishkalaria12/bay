//! Exported application lifetime and incoming host event queue.
use bay_engine::{
    chromium::{self as engine, ffi},
    host::AppEvent,
};
use std::{
    cell::RefCell,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

thread_local! {
    static API: RefCell<Option<Box<ffi::AppApi>>> = const { RefCell::new(None) };
    static PRESSURE: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
    static STOPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(target_os = "linux")]
struct Driver {
    dispatch: std::rc::Rc<dyn Fn()>,
    refresh: std::rc::Rc<dyn Fn()>,
    stop: std::rc::Rc<dyn Fn()>,
}
#[cfg(target_os = "linux")]
thread_local! { static DRIVER: RefCell<Option<Driver>> = const { RefCell::new(None) }; }

/// Chromium's clipboard: GPUI has no display connection of its own here.
#[cfg(target_os = "linux")]
struct HostClipboard;
#[cfg(target_os = "linux")]
impl gpui_platform_linux::LinuxHostClipboard for HostClipboard {
    fn write_text(&self, text: &str) {
        engine::services::call("BayShell", "writeText", &serde_json::json!([text]), |_| ());
    }
    fn read_text(&self, done: Box<dyn FnOnce(Option<String>)>) {
        engine::services::call(
            "BayShell",
            "readText",
            &serde_json::json!([]),
            move |answer| {
                done(
                    answer
                        .ok()
                        .and_then(|text| text.as_str().map(str::to_owned)),
                );
            },
        );
    }
}

#[cfg(target_os = "linux")]
pub(super) fn application() -> gpui::Application {
    use std::{os::fd::AsRawFd, rc::Rc};
    let driver = Rc::new(
        gpui_platform::attached_linux_driver().expect("Chromium's attached Linux GPUI driver"),
    );
    driver.set_clipboard(Rc::new(HostClipboard));
    let refresh: Rc<dyn Fn()> = Rc::new({
        let driver = driver.clone();
        move || {
            let registration = driver.registration();
            if !matches!(
                registration.status,
                gpui_platform_linux::LinuxHostStatus::Running
                    | gpui_platform_linux::LinuxHostStatus::StopRequested
            ) {
                if let Some(h) = engine::host() {
                    unsafe { h.set_dispatch_watch.unwrap()(h.host, -1, -1) };
                }
                return;
            }
            let delay = registration.deadline.map_or(-1, |deadline| {
                deadline
                    .saturating_duration_since(std::time::Instant::now())
                    .as_micros()
                    .min(i64::MAX as u128) as i64
            });
            if let Some(h) = engine::host() {
                unsafe {
                    h.set_dispatch_watch.unwrap()(h.host, registration.readiness.as_raw_fd(), delay)
                };
            }
        }
    });
    let dispatch: Rc<dyn Fn()> = Rc::new({
        let driver = driver.clone();
        let refresh = refresh.clone();
        move || {
            if let Err(error) = driver.dispatch() {
                eprintln!("bay Linux GPUI dispatch: {error:#}");
            }
            refresh();
        }
    });
    let stop: Rc<dyn Fn()> = Rc::new({
        let driver = driver.clone();
        move || {
            let _ = driver.shutdown();
        }
    });
    let platform = driver.platform();
    DRIVER.with_borrow_mut(|slot| {
        *slot = Some(Driver {
            dispatch,
            refresh,
            stop,
        })
    });
    gpui::Application::with_platform(platform)
}
unsafe extern "C" fn app_event(_: *mut c_void, event: *const ffi::AppEvent) {
    if event.is_null() || unsafe { *event.cast::<u32>() } < size_of::<ffi::AppEvent>() as u32 {
        return;
    }
    let event = unsafe { *event };
    let value = match event.kind {
        ffi::APP_QUIT => AppEvent::Quit,
        ffi::APP_QUIT_CANCELLED => AppEvent::QuitCancelled,
        ffi::APP_REOPEN => AppEvent::Reopen,
        ffi::APP_ACTIVE => AppEvent::Active(true),
        ffi::APP_INACTIVE => AppEvent::Active(false),
        ffi::APP_MEMORY_PRESSURE => AppEvent::Pressure(event.value.clamp(0, 2) as u8),
        ffi::APP_ADOPT_PAGE => {
            let json = unsafe { event.text.to_string() };
            let Some(offer) = bay_engine::host::PageOffer::decode(&json) else {
                return;
            };
            AppEvent::AdoptPage(offer)
        }
        ffi::APP_OPEN_URLS => {
            let json = unsafe { event.text.to_string() };
            let Some(event) = bay_engine::host::decode_app_event(&format!("open:{json}")) else {
                return;
            };
            event
        }
        _ => return,
    };
    engine::emit_app(value);
}
unsafe extern "C" fn service_event(
    _: *mut c_void,
    module: ffi::Str,
    event: ffi::Str,
    payload: ffi::Str,
) {
    let (module, event, json) =
        unsafe { (module.to_string(), event.to_string(), payload.to_string()) };
    let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
    if module == "BayShell"
        && event == "onAppEvent"
        && let Some(kind) = value["type"].as_str()
        && let Some(event) = bay_engine::host::decode_app_event(kind)
    {
        engine::emit_app(event);
    }
    if module == "BayCEF" && event == "onSystemState" {
        let level = match value["memoryPressure"].as_str() {
            Some("critical") => 2,
            Some("warning") => 1,
            _ => 0,
        };
        if PRESSURE.with(|slot| slot.replace(Some(level))) != Some(level) {
            engine::emit_app(AppEvent::Pressure(level));
        }
    }
    engine::services::emit(module, event, value);
}
unsafe extern "C" fn page_event(_: *mut c_void, key: ffi::Str, event: ffi::Str, payload: ffi::Str) {
    engine::shell::emit_page(
        unsafe { key.to_string() },
        unsafe { event.to_string() },
        unsafe { payload.to_string() },
    );
}
unsafe extern "C" fn dispatch(_: *mut c_void) {
    #[cfg(target_os = "linux")]
    if let Some(dispatch) = DRIVER.with_borrow(|d| d.as_ref().map(|d| d.dispatch.clone())) {
        dispatch();
    }
}
/// The app's `bay_gpui_app_start`: installs the host and, on the next host task, runs `launch`.
///
/// # Safety
/// Called once by Chromium on its UI thread with live, versioned ABI tables.
pub unsafe fn start(
    host: *const ffi::HostApi,
    params: *const ffi::StartParams,
    launch: fn(),
) -> *const ffi::AppApi {
    let result = catch_unwind(AssertUnwindSafe(
        || -> Result<*const ffi::AppApi, String> {
            unsafe { engine::install(host, params) }?;
            #[cfg(target_os = "linux")]
            {
                let namespace = unsafe { (*params).user_data_root.to_string() };
                if namespace.is_empty() {
                    engine::uninstall();
                    return Err("missing Chromium user-data directory".into());
                }
                bay_secrets::set_sync_key_namespace(namespace);
            }
            STOPPED.with(|s| s.set(false));
            let api = Box::new(ffi::AppApi {
                abi_version: ffi::ABI_VERSION,
                struct_size: size_of::<ffi::AppApi>() as u32,
                context: ptr::null_mut(),
                app_event: Some(app_event),
                service_event: Some(service_event),
                page_event: Some(page_event),
                dispatch: Some(dispatch),
            });
            let pointer = &*api as *const ffi::AppApi;
            API.with_borrow_mut(|slot| *slot = Some(api));
            // Launch on the next host task, after C++ has installed the returned app table.
            engine::defer(move || {
                launch();
                #[cfg(target_os = "linux")]
                if let Some(refresh) = DRIVER.with_borrow(|d| d.as_ref().map(|d| d.refresh.clone()))
                {
                    refresh();
                }
            });
            Ok(pointer)
        },
    ));
    match result {
        Ok(Ok(api)) => api,
        Ok(Err(error)) => {
            eprintln!("bay GPUI startup: {error}");
            ptr::null()
        }
        Err(_) => {
            eprintln!("bay GPUI startup panicked");
            ptr::null()
        }
    }
}
/// The app's `bay_gpui_app_stop`: `release_app` lets the app go before the host's UI loop and services shut down.
pub fn stop(release_app: fn()) {
    if STOPPED.with(|s| s.replace(true)) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        #[cfg(target_os = "linux")]
        {
            if let Some(h) = engine::host() {
                unsafe { h.set_dispatch_watch.unwrap()(h.host, -1, -1) };
            }
            if let Some(stop) = DRIVER.with_borrow(|d| d.as_ref().map(|d| d.stop.clone())) {
                stop();
            }
        }
        release_app();
        #[cfg(target_os = "linux")]
        {
            let driver = DRIVER.with_borrow_mut(Option::take);
            drop(driver);
        }
        engine::uninstall();
        let api = API.with_borrow_mut(Option::take);
        drop(api);
    }));
}
#[cfg_attr(any(target_os = "windows", target_os = "linux"), unsafe(no_mangle))]
pub extern "C" fn bay_gpui_app_abi_version() -> u32 {
    ffi::ABI_VERSION
}
