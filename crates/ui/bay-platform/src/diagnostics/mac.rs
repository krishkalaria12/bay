use core_foundation_sys::{base::CFRelease, runloop::*};
use mach2::{thread_act::thread_get_state, traps::mach_task_self, vm::mach_vm_read_overwrite};
use serde_json::{Value, json};
use std::{ffi::c_void, ptr, sync::OnceLock};
static MAIN: OnceLock<u32> = OnceLock::new();

#[repr(transparent)]
#[derive(Clone, Copy)]
struct DispatchPtr(*mut c_void);
// SAFETY: libdispatch queues and timer sources are thread-safe handles.
unsafe impl Send for DispatchPtr {}
unsafe impl Sync for DispatchPtr {}

static WATCHDOG_TIMER: OnceLock<DispatchPtr> = OnceLock::new();

const DISPATCH_TIME_NOW: u64 = 0;
const DISPATCH_TIME_FOREVER: u64 = u64::MAX;

unsafe extern "C" {
    static _dispatch_source_type_timer: c_void;
    fn dispatch_queue_create(label: *const libc::c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_source_create(
        source_type: *const c_void,
        handle: usize,
        mask: usize,
        queue: *mut c_void,
    ) -> *mut c_void;
    fn dispatch_source_set_event_handler_f(
        source: *mut c_void,
        handler: extern "C" fn(*mut c_void),
    );
    fn dispatch_source_set_timer(source: *mut c_void, start: u64, interval: u64, leeway: u64);
    fn dispatch_resume(object: *mut c_void);
    fn dispatch_time(when: u64, delta: i64) -> u64;
}

/// Initializes a one-shot disarmable GCD timer for the main-thread freeze watchdog.
/// Unlike a Condvar thread with `wait_timeout`, disarming on `BeforeWaiting` cancels
/// the kernel timer so short idle run-loop turns cause zero extra wakeups.
pub fn watchdog_init(handler: extern "C" fn(*mut c_void)) {
    WATCHDOG_TIMER.get_or_init(|| unsafe {
        let queue = dispatch_queue_create(c"bay.watchdog".as_ptr(), ptr::null());
        let timer = dispatch_source_create(ptr::addr_of!(_dispatch_source_type_timer), 0, 0, queue);
        dispatch_source_set_event_handler_f(timer, handler);
        dispatch_source_set_timer(timer, DISPATCH_TIME_FOREVER, DISPATCH_TIME_FOREVER, 0);
        dispatch_resume(timer);
        DispatchPtr(timer)
    });
}

pub fn watchdog_arm(delay_ms: u64) {
    if let Some(timer) = WATCHDOG_TIMER.get() {
        unsafe {
            let start = dispatch_time(DISPATCH_TIME_NOW, (delay_ms as i64) * 1_000_000);
            // A 50 ms coalescing window used to miss short freezes entirely.
            dispatch_source_set_timer(timer.0, start, DISPATCH_TIME_FOREVER, 1_000_000);
        }
    }
}

pub fn watchdog_disarm() {
    if let Some(timer) = WATCHDOG_TIMER.get() {
        unsafe {
            dispatch_source_set_timer(timer.0, DISPATCH_TIME_FOREVER, DISPATCH_TIME_FOREVER, 0);
        }
    }
}

extern "C" fn activity(_: CFRunLoopObserverRef, activity: CFRunLoopActivity, _: *mut c_void) {
    (crate::hooks::hooks().run_loop_busy)(
        activity != kCFRunLoopBeforeWaiting && activity != kCFRunLoopExit,
    );
}

/// Install once on the main thread. The run loop retains the observer.
pub fn observe() {
    // SAFETY: the process owns this main thread for the observer's lifetime.
    // The callback has no borrowed state and the CF objects are checked before use.
    unsafe {
        if MAIN
            .set(libc::pthread_mach_thread_np(libc::pthread_self()))
            .is_err()
        {
            return;
        }
        let observer = CFRunLoopObserverCreate(
            ptr::null(),
            kCFRunLoopBeforeWaiting | kCFRunLoopAfterWaiting | kCFRunLoopExit | kCFRunLoopEntry,
            1,
            0,
            activity,
            ptr::null_mut(),
        );
        if !observer.is_null() {
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
            CFRelease(observer.cast());
        }
    }
}

// Mach copies into our buffer or returns an error, even when the thread has
// moved on and an address is no longer readable. No application thread is
// suspended, which avoids deadlocks in dyld or the allocator.
fn read<const N: usize>(at: u64) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    let mut n = 0;
    // SAFETY: the output is an initialized N-byte array and stays alive until
    // the kernel has copied at most N bytes into it.
    let status = unsafe {
        mach_vm_read_overwrite(
            mach_task_self(),
            at,
            N as u64,
            bytes.as_mut_ptr() as u64,
            &mut n,
        )
    };
    (status == 0 && n == N as u64).then_some(bytes)
}

fn image_uuid(base: u64) -> Option<String> {
    let header = read::<32>(base)?;
    if u32::from_ne_bytes(header[..4].try_into().ok()?) != 0xfeedfacf {
        return None;
    }
    let mut cmd = base.checked_add(32)?;
    for _ in 0..u32::from_ne_bytes(header[16..20].try_into().ok()?).min(256) {
        let entry = read::<24>(cmd)?;
        let size = u32::from_ne_bytes(entry[4..8].try_into().ok()?);
        if size < 8 {
            return None;
        }
        if u32::from_ne_bytes(entry[..4].try_into().ok()?) == 0x1b && size == 24 {
            let mut uuid = String::with_capacity(36);
            for (i, b) in entry[8..].iter().enumerate() {
                if matches!(i, 4 | 6 | 8 | 10) {
                    uuid.push('-');
                }
                use std::fmt::Write;
                write!(&mut uuid, "{b:02X}").ok()?;
            }
            return Some(uuid);
        }
        cmd = cmd.checked_add(size.into())?;
    }
    None
}

fn relative_frames(addresses: &[u64]) -> Vec<Value> {
    let mut frames = Vec::new();
    let mut uuids = std::collections::HashMap::new();
    for &address in addresses {
        // Strip pointer authentication bits from arm64 return addresses.
        let address = address & 0x0000_ffff_ffff_ffff;
        let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
        // SAFETY: dladdr tests membership; it doesn't dereference the address.
        if unsafe { libc::dladdr(address as *const c_void, info.as_mut_ptr()) } == 0 {
            continue;
        }
        // SAFETY: dladdr succeeded and initialized the output.
        let info = unsafe { info.assume_init() };
        let base = info.dli_fbase as u64;
        let Some(offset) = address.checked_sub(base) else {
            continue;
        };
        if offset > u32::MAX.into() {
            continue;
        }
        // Keep only the executable and its bundled Chromium framework.
        // SAFETY: dyld's main image exists for the lifetime of the process.
        if base != unsafe { mach2::dyld::_dyld_get_image_header(0) } as u64 {
            if info.dli_fname.is_null() {
                continue;
            }
            // Read via the kernel, without borrowing a potentially unloading path.
            let Some(path) = read::<1024>(info.dli_fname as u64) else {
                continue;
            };
            let path = path.split(|b| *b == 0).next().unwrap_or_default();
            if !path.ends_with(b"/Chromium Framework") {
                continue;
            }
        }
        let Some(uuid) = uuids.entry(base).or_insert_with(|| image_uuid(base)) else {
            continue;
        };
        frames.push(json!({"image_uuid":uuid,"offset":offset}));
    }
    frames
}

pub fn current_stack() -> Vec<Value> {
    let mut stack = [ptr::null_mut(); 64];
    // SAFETY: backtrace writes at most the supplied number of addresses.
    let count = unsafe { libc::backtrace(stack.as_mut_ptr(), stack.len() as i32) };
    let addresses = stack
        .iter()
        .take(count.max(0) as usize)
        .map(|&a| a as u64)
        .collect::<Vec<_>>();
    relative_frames(&addresses)
}

/// Capture now. Let the watchdog verify the turn before slower image lookups.
/// Only bounded, module-relative frames are available to the caller.
pub fn main_stack() -> impl FnOnce() -> Vec<Value> {
    let addresses = main_addresses();
    move || relative_frames(&addresses)
}

fn main_addresses() -> Vec<u64> {
    #[cfg(target_arch = "aarch64")]
    use mach2::{
        structs::arm_thread_state64_t as Registers, thread_status::ARM_THREAD_STATE64 as FLAVOR,
    };
    #[cfg(target_arch = "x86_64")]
    use mach2::{
        structs::x86_thread_state64_t as Registers, thread_status::x86_THREAD_STATE64 as FLAVOR,
    };
    let Some(&thread) = MAIN.get() else {
        return vec![];
    };
    let mut state = Registers::default();
    let mut n = Registers::count();
    // SAFETY: the requested architecture and output layout/count match.
    if unsafe { thread_get_state(thread, FLAVOR, ptr::addr_of_mut!(state).cast(), &mut n) } != 0
        || n != Registers::count()
    {
        return vec![];
    }
    #[cfg(target_arch = "aarch64")]
    let (mut fp, pc) = (state.__fp, state.__pc);
    #[cfg(target_arch = "x86_64")]
    let (mut fp, pc) = (state.__rbp, state.__rip);
    let mut addresses = vec![pc];
    while addresses.len() < 64 && fp != 0 && fp.is_multiple_of(8) {
        let Some(pair) = read::<16>(fp) else {
            break;
        };
        let next = u64::from_ne_bytes(pair[..8].try_into().unwrap());
        let address = u64::from_ne_bytes(pair[8..].try_into().unwrap());
        addresses.push(address);
        if next <= fp || next - fp > 8 * 1024 * 1024 {
            break;
        }
        fp = next;
    }
    addresses
}
