//! Chromium's browser-owned Windows/Linux host. Every operation stays on its UI thread.
use crate::host::AppEvent;
use std::{
    cell::RefCell,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    rc::Rc,
};

pub mod ffi;
pub mod services;
pub mod shell;

type AppSink = Rc<dyn Fn(AppEvent)>;

thread_local! {
    static HOST: RefCell<Option<ffi::HostApi>> = const { RefCell::new(None) };
    static DOCUMENT_ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static APP_SINK: RefCell<Option<AppSink>> = const { RefCell::new(None) };
    static ENGINE_SINK: RefCell<Option<bay_engine_api::Sink>> = const { RefCell::new(None) };
}

/// Installs and checks the full ABI before the application is constructed.
/// # Safety
/// Both tables must be readable through their advertised size on the host UI thread.
/// The host's callbacks/context must remain valid until `uninstall` finishes.
pub unsafe fn install(
    host: *const ffi::HostApi,
    params: *const ffi::StartParams,
) -> Result<(), String> {
    if host.is_null() || params.is_null() {
        return Err("missing GPUI host".into());
    }
    // Read only the common prefix before accessing the complete versioned table.
    let prefix = host.cast::<u32>();
    let advertised_size = unsafe { *prefix.add(1) } as usize;
    if unsafe { *prefix } != ffi::ABI_VERSION
        || advertised_size < std::mem::offset_of!(ffi::HostApi, window_set_a11y_tree)
    {
        return Err("incompatible GPUI host ABI".into());
    }
    if unsafe { *params.cast::<u32>() } < size_of::<ffi::StartParams>() as u32 {
        return Err("incomplete GPUI startup parameters".into());
    }
    let mut host_copy: ffi::HostApi = unsafe { std::mem::zeroed() };
    // Optional entries are function pointers. Never install half a callback from a short tail.
    let copy_len = advertised_size.min(size_of::<ffi::HostApi>());
    let copy_len = copy_len - copy_len % size_of::<usize>();
    unsafe {
        std::ptr::copy_nonoverlapping(
            host.cast::<u8>(),
            (&raw mut host_copy).cast::<u8>(),
            copy_len,
        );
    }
    let host = host_copy;
    macro_rules! required { ($($field:ident),+ $(,)?) => { $(if host.$field.is_none() { return Err(concat!("missing host call: ", stringify!($field)).into()); })+ }; }
    required!(
        post_task,
        reply_quit,
        request_quit,
        set_dispatch_watch,
        engine_abi_version,
        engine_call,
        service_invoke,
        window_create,
        window_retain,
        window_release,
        window_close,
        window_show,
        window_place,
        window_get_state,
        window_command,
        window_set_title,
        window_set_opacity,
        window_set_text_input,
        window_request_frame,
        reply_key,
        frame_reserve,
        frame_submit,
        frame_cancel,
        page_mount,
        page_attach,
        page_detach,
        page_activate,
        page_focus,
        page_unmount,
        window_detach,
        page_command,
        page_release_offer
    );
    if unsafe { host.engine_abi_version.unwrap()(host.host) } != bay_engine_api::ABI_VERSION {
        return Err("incompatible engine ABI".into());
    }
    let root = unsafe { (*params).document_root.to_string() };
    if root.is_empty() {
        return Err("missing document root".into());
    }
    HOST.with_borrow_mut(|slot| -> Result<(), String> {
        if slot.is_some() {
            return Err("GPUI host already started".into());
        }
        *slot = Some(host);
        Ok(())
    })?;
    DOCUMENT_ROOT.with_borrow_mut(|slot| *slot = Some(root.into()));
    Ok(())
}

/// Copies the checked host table. Its context remains UI-thread confined.
pub fn host() -> Option<ffi::HostApi> {
    HOST.with_borrow(|host| *host)
}
pub fn document_root() -> Option<PathBuf> {
    DOCUMENT_ROOT.with_borrow(Clone::clone)
}

/// Schedules callbacks outside GPUI entity borrows. A dropped host task drops the closure too.
pub fn defer(callback: impl FnOnce() + 'static) {
    let Some(host) = host() else {
        return;
    };
    let callback: Box<Box<dyn FnOnce()>> = Box::new(Box::new(callback));
    unsafe extern "C" fn run(context: *mut c_void, execute: i32) {
        let callback = unsafe { Box::from_raw(context.cast::<Box<dyn FnOnce()>>()) };
        if execute != 0 && catch_unwind(AssertUnwindSafe(callback)).is_err() {
            eprintln!("bay: a queued host callback panicked");
        }
    }
    unsafe { host.post_task.unwrap()(host.host, run, Box::into_raw(callback).cast()) };
}

pub fn on_app_event(handler: impl Fn(AppEvent) + 'static) {
    APP_SINK.with_borrow_mut(|slot| *slot = Some(Rc::new(handler)));
}
pub fn emit_app(event: AppEvent) {
    defer(move || {
        if let Some(handler) = APP_SINK.with_borrow(Clone::clone) {
            handler(event);
        }
    });
}
pub fn reply_terminate(quit: bool) {
    if let Some(host) = host() {
        unsafe { host.reply_quit.unwrap()(host.host, quit.into()) };
    }
}
pub fn terminate() {
    if let Some(host) = host() {
        unsafe { host.request_quit.unwrap()(host.host) };
    }
}
pub fn system_state() -> (u64, bool, bool) {
    let state = services::ask("BayCEF", "systemState", &serde_json::json!([])).unwrap_or_default();
    (
        state["physicalMemory"].as_f64().unwrap_or(0.).max(0.) as u64,
        state["lowPowerMode"].as_bool().unwrap_or(false),
        state["onBattery"].as_bool().unwrap_or(false),
    )
}

/// Called after host window delegates have detached, before the host loop stops.
pub fn uninstall() {
    services::clear();
    shell::clear();
    APP_SINK.with_borrow_mut(|s| *s = None);
    ENGINE_SINK.with_borrow_mut(|s| *s = None);
    DOCUMENT_ROOT.with_borrow_mut(|s| *s = None);
    HOST.with_borrow_mut(|s| *s = None);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NativeEngine;
impl bay_engine_api::Engine for NativeEngine {
    fn abi_version(&self) -> i32 {
        host().map_or(0, |h| unsafe { h.engine_abi_version.unwrap()(h.host) })
    }
    fn send(&self, call: bay_engine_api::Call, reply: bay_engine_api::Reply) {
        if let Some(error) = bay_engine_api::refusal(&call) {
            reply(error);
            return;
        }
        let Some(host) = host() else {
            reply(serde_json::json!({"error":"host stopped"}));
            return;
        };
        unsafe extern "C" fn done(context: *mut c_void, json: ffi::Str) {
            let reply = unsafe { Box::from_raw(context.cast::<bay_engine_api::Reply>()) };
            let value = serde_json::from_str(&unsafe { json.to_string() })
                .unwrap_or_else(|_| serde_json::json!({"error":"invalid engine reply"}));
            defer(move || reply(value));
        }
        // Arguments may carry passwords, cookies and card numbers: neither copy outlives the call.
        let mut call = call;
        let args = zeroize::Zeroizing::new(call.args.to_string());
        wipe(&mut call.args);
        unsafe {
            host.engine_call.unwrap()(
                host.host,
                ffi::Str::new(&call.name),
                ffi::Str::new(&call.profile),
                ffi::Str::new(&args),
                done,
                Box::into_raw(Box::new(reply)).cast(),
            )
        };
    }
    fn set_sink(&self, sink: bay_engine_api::Sink) {
        ENGINE_SINK.with_borrow_mut(|slot| *slot = Some(sink));
    }
}
fn wipe(value: &mut serde_json::Value) {
    use zeroize::Zeroize;
    match value {
        serde_json::Value::String(text) => text.zeroize(),
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe),
        serde_json::Value::Object(fields) => fields.values_mut().for_each(wipe),
        _ => {}
    }
}
pub(crate) fn engine_event(topic: String, payload: serde_json::Value) {
    if let Some(sink) = ENGINE_SINK.with_borrow(Clone::clone) {
        sink(bay_engine_api::Event { topic, payload });
    }
}

#[cfg(test)]
mod tests;
