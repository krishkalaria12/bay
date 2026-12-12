//! Requests claimed from Bay's primary terminal connection. Running a command
//! is never a user gesture and never starts an inactive plugin.
use super::*;
use bay_runtime::cli::plugins::{Request, exports, parse, source_status};

pub(crate) async fn request(frame: &Value, cx: &mut AsyncApp) -> Answer {
    match parse(frame)? {
        Request::List => {
            if !loaded() {
                return Err("Bay is still loading plugins".into());
            }
            let grants = approvals();
            let snapshot: Vec<_> = entries()
                .into_iter()
                .map(|entry| {
                    let watcher = super::development::status(&entry.manifest.id);
                    (entry, watcher)
                })
                .collect();
            // Approval journals live on disk. Read them away from the UI thread.
            let rows = cx
                .background_executor()
                .spawn(async move {
                    snapshot
                        .into_iter()
                        .map(|(entry, watcher)| {
                            list_entry(entry, watcher.as_deref(), grants.as_deref())
                        })
                        .collect()
                })
                .await;
            Ok(Value::Array(rows))
        }
        Request::Distribution { op, args } => {
            cx.update(|cx| super::distribution::request(op, args, cx))
        }
        Request::Run { id, command, input } => {
            // Consult the approved, running generation. The installed copy may
            // already be changing while a staged update is under review.
            let generation = cx
                .update(|cx| allowed(id, command, cx))
                .ok_or("Plugin CLI command unavailable or unapproved")?;
            let args = json!({"source":"cli","input":input});
            let result = run_in_plugin(id, "command", command, args, RUN_MS, false, cx).await;
            if cx.update(|cx| allowed(id, command, cx)) != Some(generation) {
                return Err("Plugin CLI command expired".into());
            }
            result
        }
    }
}

fn list_entry(entry: Entry, watcher: Option<&str>, grants: Option<&std::path::Path>) -> Value {
    let manifest = entry.manifest;
    let source = grants.and_then(|dir| {
        bay_runtime::plugin_install::active_source(dir, &manifest.id)
            .ok()
            .flatten()
    });
    let (source, dev) = source_status(source.as_deref(), watcher);
    let status = match entry.status {
        Status::Off => "off",
        Status::Starting => "starting",
        Status::Running => "running",
        Status::Failed => "failed",
    };
    json!({
        "id": manifest.id, "name": manifest.name, "version":manifest.version,
        "enabled":entry.enabled, "source":source, "dev":dev, "status":status,
        "commands":exports(&manifest).collect::<Vec<_>>()
    })
}

fn allowed(id: &str, command: &str, cx: &App) -> Option<u64> {
    if halted() || recovery::safe_mode() || removing(id) {
        return None;
    }
    MODEL.with_borrow(|model| {
        let scope = model.shell.as_ref()?.read(cx).plugin_browser_scope().ok()?;
        let live = model.running.get(id)?;
        let instance = live.portable.as_ref()?;
        (live.ready
            && instance.scope.as_ref() == Some(&scope)
            && instance.resources.active()
            && instance.approved()
            && exports(&instance.package.manifest).any(|name| name == command))
        .then_some(live.generation)
    })
}
