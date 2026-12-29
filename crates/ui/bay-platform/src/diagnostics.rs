//! Native process and run-loop observations. Only aggregates and module-relative
//! code offsets leave this adapter. Never return executable names or arguments.
use serde_json::{Value, json};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{current_stack, main_stack, observe, watchdog_arm, watchdog_disarm, watchdog_init};
#[cfg(not(target_os = "macos"))]
pub fn main_stack() -> impl FnOnce() -> Vec<Value> {
    Vec::new
}
#[cfg(not(target_os = "macos"))]
pub fn current_stack() -> Vec<Value> {
    Vec::new()
}

/// Refresh on a background thread. Command lines are requested only for our
/// own descendants, whose role is identified by Chromium's fixed --type flag.
pub fn memory() -> Value {
    let Ok(me) = sysinfo::get_current_pid() else {
        return json!({});
    };
    let mut system = System::new();
    let basic = ProcessRefreshKind::new().with_memory();
    system.refresh_processes_specifics(ProcessesToUpdate::All, basic);
    let mut ids = std::collections::HashSet::from([me]);
    for _ in 0..4 {
        let before = ids.len();
        for (pid, process) in system.processes() {
            if process.parent().is_some_and(|parent| ids.contains(&parent)) {
                ids.insert(*pid);
            }
        }
        if ids.len() == before {
            break;
        }
    }
    let ids = Vec::from_iter(ids);
    let ours = ProcessesToUpdate::Some(&ids);
    system.refresh_processes_specifics(ours, basic.with_cmd(UpdateKind::OnlyIfNotSet).with_cpu());
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    system.refresh_processes_specifics(ours, basic.with_cpu());
    let Some(browser) = system.process(me) else {
        return json!({});
    };
    let mut gpu = 0;
    let mut total = 0;
    let mut renderers = 0;
    let mut renderer = 0;
    for process in ids.iter().filter_map(|id| system.process(*id)) {
        total += process.memory();
        if process.cmd().iter().any(|arg| arg == "--type=renderer") {
            renderer += process.memory();
            renderers += 1;
        } else if process.cmd().iter().any(|arg| arg == "--type=gpu-process") {
            gpu += process.memory();
        }
    }
    json!({"memory_browser_mb":browser.memory()>>20,"memory_renderer_mb":renderer>>20,"memory_gpu_mb":gpu>>20,"memory_total_mb":total>>20,"memory_renderers":renderers,"memory_cpu_pct":browser.cpu_usage().round() as u64})
}

pub fn os_version() -> String {
    System::os_version().unwrap_or_default()
}

pub fn physical_memory_gb() -> u64 {
    let mut system = System::new();
    system.refresh_memory();
    system.total_memory() >> 30
}

/// The last boot, in the same UTC millisecond scale as the saved launch.
pub fn boot_time_ms() -> Option<f64> {
    let seconds = System::boot_time();
    (seconds > 0).then_some(seconds as f64 * 1000.)
}
