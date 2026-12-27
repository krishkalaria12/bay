//! Files: open/save pickers, open/reveal/trash/copy actions and file icons.
//!
//! Pickers answer through a callback on every desktop: the Chromium host's pickers are asynchronous.

use super::services::ServiceParent;

pub use bay_engine::host::FileAction;

/// Accepts files from the captured window's trusted native drop record.
#[cfg(target_os = "macos")]
pub fn accept_drop(
    parent: ServiceParent,
    paths: Vec<String>,
    done: impl FnOnce(serde_json::Value) + 'static,
) {
    let _ = parent;
    super::services::call(
        "localFiles.grant",
        &serde_json::json!({ "paths": paths }),
        done,
    );
}

/// Read system capture metadata only in the Library folder chosen by the user.
pub fn screenshots(
    folder: &str,
    since_ms: i64,
) -> impl Future<Output = serde_json::Value> + 'static {
    super::services::answer(
        "localFiles.screenshots",
        serde_json::json!({"root": folder, "since": since_ms}),
    )
}

/// Open File…: the chosen files as file:// addresses (none when cancelled).
#[cfg(target_os = "macos")]
pub fn choose_files(parent: ServiceParent, done: impl FnOnce(Vec<String>) + 'static) {
    let _ = parent;
    done(bay_engine::macos::shell::choose_files());
}

/// A folder for a Shared Folder: its path, None when cancelled.
#[cfg(target_os = "macos")]
pub fn choose_folder(parent: ServiceParent, done: impl FnOnce(Option<String>) + 'static) {
    let _ = parent;
    done(bay_engine::macos::shell::choose_folder());
}

/// A folder chosen in a picker with this button title and message: its path, None when cancelled.
#[cfg(target_os = "macos")]
pub fn choose_folder_titled(
    parent: ServiceParent,
    prompt: &str,
    message: &str,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let _ = parent;
    done(bay_engine::macos::system::choose_folder(prompt, message));
}

#[cfg(target_os = "macos")]
pub use bay_engine::macos::shell::{file_action, file_icon};

#[cfg(target_os = "macos")]
pub fn perform(action: FileAction, path: &str, done: impl FnOnce(bool) + 'static) {
    done(bay_engine::macos::shell::file_action(action, path));
}

/// Reconnect a saved pin through its captured native parent without changing its root alias.
#[cfg(target_os = "macos")]
pub fn reconnect(
    parent: ServiceParent,
    root: &str,
    kind: &str,
    done: impl FnOnce(Result<bool, String>) + 'static,
) {
    let _ = parent;
    super::services::call(
        "localFiles.reconnect",
        &serde_json::json!({"root":root,"kind":kind}),
        move |answer| {
            if let Some(error) = answer.get("error") {
                done(Err(error
                    .as_str()
                    .unwrap_or("Local-file reconnect failed")
                    .into()));
            } else {
                done(Ok(answer["located"] == true));
            }
        },
    );
}

/// A picked file's file:// address as a path on this desktop (a path stays as it is).
pub fn local_path(file: &str) -> String {
    let Some(rest) = file.strip_prefix("file://") else {
        return file.to_owned();
    };
    let path = bay_core::js::decode_uri_component(rest).unwrap_or_else(|| rest.to_owned());
    // file:///C:/x on Windows.
    match path.strip_prefix('/') {
        Some(drive) if cfg!(windows) && drive.as_bytes().get(1) == Some(&b':') => drive.to_owned(),
        _ => path,
    }
}

/// One file the person picks, as a path (None when cancelled).
pub fn choose_file(parent: ServiceParent, done: impl FnOnce(Option<String>) + 'static) {
    choose_files(parent, move |files| {
        done(files.first().map(|file| local_path(file)))
    });
}

/// Opens a local file and reports a failed host operation after it completes.
pub fn open_with_feedback(path: &str, window: &str, title: &'static str, cx: &mut gpui::App) {
    let window = window.to_owned();
    super::answer(
        cx,
        |done| perform(FileAction::Open, path, done),
        move |ok, cx| {
            if !ok {
                (crate::hooks::hooks().toast)(
                    cx,
                    &window,
                    title,
                    "The file may have been moved or deleted.",
                );
            }
        },
    );
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use chromium::*;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
mod chromium {
    use super::ServiceParent;
    use bay_engine::chromium::services as host;
    use bay_engine::host::FileAction;
    use serde_json::{Value, json};

    pub fn accept_drop(
        parent: ServiceParent,
        _paths: Vec<String>,
        done: impl FnOnce(Value) + 'static,
    ) {
        // The browser recorded the OS paths before emitting the drop event. No
        // caller-selected paths cross this permission boundary.
        parent.call("BayLocalFiles", "acceptDrop", &json!([]), move |answer| {
            done(answer.unwrap_or_else(|error| json!({ "errors": [error] })));
        });
    }

    fn path(answer: Result<Value, String>) -> Option<String> {
        let value = answer.ok()?;
        value
            .as_str()
            .or_else(|| value["path"].as_str())
            .map(str::to_owned)
    }

    pub fn reconnect(
        parent: ServiceParent,
        root: &str,
        kind: &str,
        done: impl FnOnce(Result<bool, String>) + 'static,
    ) {
        parent.call(
            "BayLocalFiles",
            "reconnect",
            &json!([root, kind]),
            move |answer| {
                done(answer.and_then(super::super::services::routes::reconnect_answer));
            },
        );
    }

    pub fn choose_files(parent: ServiceParent, done: impl FnOnce(Vec<String>) + 'static) {
        parent.call("BayShell", "pickFiles", &json!([]), move |answer| {
            done(
                answer
                    .ok()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default(),
            )
        });
    }

    /// The host grants the picked folder for Shared Folders as it answers.
    pub fn choose_folder(parent: ServiceParent, done: impl FnOnce(Option<String>) + 'static) {
        parent.call("BaySharedFolders", "pick", &json!([]), move |answer| {
            done(path(answer))
        });
    }

    /// The host's folder picker has its own title; the prompt and message are not shown.
    pub fn choose_folder_titled(
        parent: ServiceParent,
        _prompt: &str,
        _message: &str,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        parent.call("BayExtensions", "chooseFolder", &json!([]), move |answer| {
            done(path(answer))
        });
    }

    /// Performs the native action, reporting completion rather than queue acceptance.
    pub fn perform(action: FileAction, path: &str, done: impl FnOnce(bool) + 'static) {
        let exists = std::path::Path::new(path).exists();
        let method = match action {
            FileAction::Exists => return done(exists),
            _ if !exists => return done(false),
            FileAction::Open => "openFile",
            FileAction::Reveal => "revealFile",
            FileAction::Trash => "moveToTrash",
            FileAction::Copy => "copyFile",
        };
        host::call("BaySystem", method, &json!([path]), move |answer| {
            done(answer.is_ok_and(|v| v != false));
        });
    }

    /// Compatibility for fire-and-forget actions and immediate existence checks.
    /// Callers needing the operation's result use `perform`.
    pub fn file_action(action: FileAction, path: &str) -> bool {
        use std::{cell::Cell, rc::Rc};
        let result = Rc::new(Cell::new(false));
        let reply = result.clone();
        perform(action, path, move |ok| {
            reply.set(ok);
            if !ok {
                eprintln!("bay: native file action failed");
            }
        });
        result.get()
    }

    /// As many as the app keeps drawn.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    const ICONS_KEPT: usize = 256;
    type IconCache = std::collections::HashMap<(String, u64), Option<Vec<u8>>>;
    thread_local! {
        static ICONS: std::cell::RefCell<IconCache> = std::cell::RefCell::default();
    }

    /// Returns a cached icon and starts one asynchronous read for a new path/size.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub fn file_icon(path: &str, size: f64) -> Option<Vec<u8>> {
        let key = (path.to_owned(), size.to_bits());
        let fresh = ICONS.with_borrow_mut(|cache| {
            if cache.contains_key(&key) {
                false
            } else {
                if cache.len() >= ICONS_KEPT {
                    cache.clear();
                }
                cache.insert(key.clone(), None);
                true
            }
        });
        if fresh {
            let reply_key = key.clone();
            host::call(
                "BaySystem",
                "fileIcon",
                &json!([path, size]),
                move |answer| {
                    use base64::Engine as _;
                    let png = answer.ok().and_then(|v| {
                        v.as_str()
                            .and_then(|s| s.strip_prefix("data:image/png;base64,"))
                            .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
                    });
                    if png.is_some() {
                        ICONS.with_borrow_mut(|cache| cache.insert(reply_key, png));
                        (crate::hooks::hooks().refresh_later)();
                    }
                },
            );
        }
        ICONS.with_borrow(|cache| cache.get(&key).cloned().flatten())
    }
}
