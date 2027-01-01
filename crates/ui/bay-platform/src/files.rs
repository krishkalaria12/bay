//! Files: open/save pickers, open/reveal/trash/copy actions and file icons.
//!
//! Pickers answer through a callback on every desktop: the Chromium host's pickers are asynchronous.

use super::services::ServiceParent;
#[cfg(target_os = "macos")]
use super::services::Verb;
use bay_runtime::downloads::icons::Key;
use bay_runtime::library::screenshots::Shot;

pub use bay_engine::host::FileAction;

/// Resolve paths before sharing any icons. Chromium supplies path-specific
/// images asynchronously. Finder needs a metadata check on a worker first.
pub async fn icon_keys(paths: Vec<String>, cx: &gpui::AsyncApp) -> Vec<(String, Key)> {
    cx.background_executor()
        .spawn(async move {
            paths
                .into_iter()
                .map(|path| {
                    #[cfg(target_os = "macos")]
                    let ordinary = bay_engine::macos::shell::ordinary_file(&path);
                    #[cfg(not(target_os = "macos"))]
                    let ordinary = false;
                    let key = Key::for_path(&path, ordinary);
                    (path, key)
                })
                .collect()
        })
        .await
}

#[cfg(target_os = "macos")]
pub async fn load_icons(
    keys: Vec<Key>,
    size: f64,
    cx: &gpui::AsyncApp,
) -> Vec<(Key, Option<Vec<u8>>)> {
    use bay_engine::macos::shell::finder_icon;
    cx.background_executor()
        .spawn(async move {
            keys.into_iter()
                .map(|key| {
                    let png = match &key {
                        Key::Extension(ext) => finder_icon(ext, size, true),
                        Key::Path(path) => finder_icon(path, size, false),
                    };
                    (key, png)
                })
                .collect()
        })
        .await
}

/// The system Downloads folder, including redirected Windows folders and XDG user directories.
pub fn downloads_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("BAY_DOWNLOADS_DIR")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(dirs::download_dir)
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
}

/// Accepts files from the captured window's trusted native drop record.
#[cfg(target_os = "macos")]
pub fn accept_drop(
    parent: ServiceParent,
    paths: Vec<String>,
    done: impl FnOnce(serde_json::Value) + 'static,
) {
    let _ = parent;
    super::services::call(
        Verb::LocalFilesGrant,
        &serde_json::json!({ "paths": paths }),
        done,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotError {
    AccessDenied,
    Temporary,
    Unavailable,
}

#[cfg(target_os = "macos")]
fn decode_screenshots(
    folder: &str,
    value: serde_json::Value,
) -> Result<Vec<Shot>, ScreenshotError> {
    let serde_json::Value::Array(rows) = value else {
        return Err(
            match value.get("error").and_then(serde_json::Value::as_str) {
                Some("access") => ScreenshotError::AccessDenied,
                Some("temporary") => ScreenshotError::Temporary,
                _ => ScreenshotError::Unavailable,
            },
        );
    };
    let empty = rows.is_empty();
    let shots: Vec<_> = rows
        .into_iter()
        .filter_map(|row| serde_json::from_value::<Shot>(row).ok())
        .filter(|shot| {
            !shot.id.is_empty()
                && std::path::Path::new(&shot.path).parent() == Some(std::path::Path::new(folder))
        })
        .collect();
    if shots.is_empty() && !empty {
        return Err(ScreenshotError::Unavailable);
    }
    Ok(shots)
}

/// What macOS marked as screen captures in the folder the person chose for the Library.
#[cfg(target_os = "macos")]
pub fn screenshots(
    folder: &str,
    since_ms: i64,
    _cx: &gpui::App,
) -> impl Future<Output = Result<Vec<Shot>, ScreenshotError>> + 'static {
    let result = super::services::answer(
        Verb::LocalFilesScreenshots,
        serde_json::json!({"root": folder, "since": since_ms}),
    );
    let folder = folder.to_owned();
    async move { decode_screenshots(&folder, result.await) }
}

/// The images in the folder the person chose for the Library: Windows and Linux mark no file as a screenshot.
#[cfg(not(target_os = "macos"))]
pub fn screenshots(
    folder: &str,
    since_ms: i64,
    cx: &gpui::App,
) -> impl Future<Output = Result<Vec<Shot>, ScreenshotError>> + 'static {
    let folder = std::path::PathBuf::from(folder);
    cx.background_executor().spawn(async move {
        bay_runtime::library::screenshots::images_in(&folder, since_ms).map_err(|error| match error
            .kind()
        {
            std::io::ErrorKind::PermissionDenied => ScreenshotError::AccessDenied,
            _ => ScreenshotError::Temporary,
        })
    })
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
        Verb::LocalFilesReconnect,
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

    /// The host's folder picker shows the prompt as its title; it has no place for the message.
    pub fn choose_folder_titled(
        parent: ServiceParent,
        prompt: &str,
        _message: &str,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        parent.call(
            "BayExtensions",
            "chooseFolder",
            &json!([prompt]),
            move |answer| done(path(answer)),
        );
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

    use super::Key;

    fn request_icon(path: &str, size: f64, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
        host::call(
            "BaySystem",
            "fileIcon",
            &json!([path, size]),
            move |answer| {
                use base64::Engine as _;
                done(answer.ok().and_then(|v| {
                    v.as_str()
                        .and_then(|s| s.strip_prefix("data:image/png;base64,"))
                        .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
                }));
            },
        );
    }

    pub async fn load_icons(
        keys: Vec<Key>,
        size: f64,
        _cx: &gpui::AsyncApp,
    ) -> Vec<(Key, Option<Vec<u8>>)> {
        futures::future::join_all(keys.into_iter().map(|key| async move {
            let (tx, rx) = futures::channel::oneshot::channel();
            let Key::Path(path) = &key else {
                return (key, None);
            };
            request_icon(path, size, move |png| {
                let _ = tx.send(png);
            });
            (key, rx.await.unwrap_or_default())
        }))
        .await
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
            request_icon(path, size, move |png| {
                if png.is_some() {
                    ICONS.with_borrow_mut(|cache| cache.insert(reply_key, png));
                    (crate::hooks::hooks().refresh_later)();
                }
            });
        }
        ICONS.with_borrow(|cache| cache.get(&key).cloned().flatten())
    }
}

#[cfg(all(test, target_os = "macos"))]
mod screenshot_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn distinguishes_empty_access_and_failed_listings() {
        let decode = |value| decode_screenshots("/shots", value);
        assert!(decode(json!([])).unwrap().is_empty());
        for value in [json!(null), json!([{}]), json!({"error":"unknown"})] {
            assert_eq!(decode(value).err(), Some(ScreenshotError::Unavailable));
        }
        assert_eq!(
            decode(json!({"error":"access"})).err(),
            Some(ScreenshotError::AccessDenied)
        );
        assert_eq!(
            decode(json!({"error":"temporary"})).err(),
            Some(ScreenshotError::Temporary)
        );
        let shots = decode(json!([
            {"id":"1","path":"/shots/a","created":12},
            {"id":"2","path":"/shots/b","created":"bad"},
            {"id":"3","path":"/other/c","created":13}
        ]))
        .unwrap();
        assert_eq!(shots.len(), 1);
        assert_eq!(shots[0].id, "1");
    }
}
