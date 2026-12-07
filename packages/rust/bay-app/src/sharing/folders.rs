//! Folders that stay shared (lib/sharedFolderService.ts, ios/SharedFoldersModule.swift): a pinned folder bound to a
//! directory of link files the person picked. The bindings and what both sides held after the last sync are
//! shared-folders.json (this Mac's own). The directories are watched (swift/Sharing.swift): a folder whose directory or
//! tabs changed syncs once things settle. The plan is bay-runtime's (sharing::folders), the files are read and written
//! here, a removed one goes to the Trash.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::platform::services;

use bay_runtime::sharing::folders::{
    BINDINGS, Binding, DirectoryLink, FolderStatus, LinkFormat, bindings_json, folder_tabs,
    link_text, parse_bindings, parse_link, plan_sync, signature, status_title, valid_file_name,
};
use bay_state::DataDir;
use bay_state::store::SharedLinkChanges;
use bay_widgets::MenuItem;
use gpui::{App, Entity, Global};

use crate::app::Shell;

const MAX_FILE: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 2000;
/// How long a folder waits for its changes to settle before it syncs (SETTLE_MS).
const SETTLE: Duration = Duration::from_millis(800);

#[derive(Default)]
struct SharedFolders {
    started: bool,
    bindings: BTreeMap<String, Binding>,
    status: HashMap<String, FolderStatus>,
    /// Each folder's tabs and its directory's modification time when it last synced.
    seen: HashMap<String, (String, Option<SystemTime>)>,
    /// The sync each folder waits to run, replaced by a later change.
    soon: HashMap<String, gpui::Task<()>>,
}

impl Global for SharedFolders {}

fn data_dir() -> Option<DataDir> {
    crate::app::data_dir()
}

fn save(bindings: &BTreeMap<String, Binding>) {
    if let Some(dir) = data_dir()
        && let Err(e) = dir.write(BINDINGS, &bindings_json(bindings))
    {
        eprintln!("bay: shared-folders.json couldn't be written: {e}");
    }
}

/// Reads the bindings and keeps the bound folders in step while the app runs (startSharedFolders): their
/// directories watched, their tabs followed.
pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    if cx.try_global::<SharedFolders>().is_some_and(|s| s.started) {
        return;
    }
    let text = data_dir().and_then(|d| d.read(BINDINGS).ok().flatten());
    let state = cx.default_global::<SharedFolders>();
    state.started = true;
    state.bindings = parse_bindings(text.as_deref());
    let ids: Vec<String> = state.bindings.keys().cloned().collect();
    watch(cx);
    for id in ids {
        cx.global_mut::<SharedFolders>()
            .status
            .insert(id.clone(), FolderStatus::Syncing);
        sync(shell, &id, cx);
    }
    let (to, mut changed) = futures::channel::mpsc::unbounded::<String>();
    services::subscribe("sharing", move |name, payload| {
        if let Some(path) = payload.get("path").and_then(|p| p.as_str())
            && name == "sharing.folderChanged"
        {
            let _ = to.unbounded_send(path.to_owned());
        }
    });
    let watched = shell.clone();
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(path) = changed.next().await {
            cx.update(|cx| directory_changed(&watched, &path, cx));
        }
    })
    .detach();
    cx.observe(shell, |shell, cx| tabs_changed(&shell, cx))
        .detach();
}

fn modified(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Watches the bound folders' directories, and only those.
fn watch(cx: &App) {
    let paths: Vec<String> = cx
        .try_global::<SharedFolders>()
        .map(|s| s.bindings.values().map(|b| b.path.clone()).collect())
        .unwrap_or_default();
    services::call(
        "sharing.watch",
        &serde_json::json!({ "paths": paths }),
        |_| (),
    );
}

/// Syncs the folder once its changes settle; a later change waits again.
fn soon(shell: &Entity<Shell>, folder_id: &str, cx: &mut App) {
    let (shell, id) = (shell.clone(), folder_id.to_owned());
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLE).await;
        cx.update(|cx| {
            cx.global_mut::<SharedFolders>().soon.remove(&id);
            sync(&shell, &id, cx);
        });
    });
    cx.global_mut::<SharedFolders>()
        .soon
        .insert(folder_id.to_owned(), task);
}

/// A watched directory changed: its folders sync soon.
fn directory_changed(shell: &Entity<Shell>, path: &str, cx: &mut App) {
    let ids: Vec<String> = cx
        .try_global::<SharedFolders>()
        .map(|s| {
            s.bindings
                .iter()
                .filter(|(_, b)| b.path == path)
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default();
    for id in ids {
        soon(shell, &id, cx);
    }
}

/// The store changed: a folder gone is unbound, one whose tabs changed since its last sync syncs soon.
fn tabs_changed(shell: &Entity<Shell>, cx: &mut App) {
    let ids: Vec<String> = cx
        .try_global::<SharedFolders>()
        .map(|s| s.bindings.keys().cloned().collect())
        .unwrap_or_default();
    for id in ids {
        let (tabs, exists) = {
            let b = &shell.read(cx).store;
            (
                signature(&folder_tabs(b, &id)),
                b.pinned_folders.contains_key(&id),
            )
        };
        if !exists {
            unbind(&id, cx);
            continue;
        }
        let state = cx.global::<SharedFolders>();
        if state.seen.get(&id).map(|(t, _)| t) != Some(&tabs) && !state.soon.contains_key(&id) {
            soon(shell, &id, cx);
        }
    }
}

/// The directory's link files, read as SharedFolderFiles.read does: regular files with a link's name, small enough;
/// a binary .webloc (what Finder writes) through plutil as XML.
fn read_dir(path: &str) -> Result<Vec<DirectoryLink>, FolderStatus> {
    let dir = Path::new(path);
    if !dir.is_dir() {
        return Err(FolderStatus::Missing);
    }
    let entries = std::fs::read_dir(dir).map_err(|_| FolderStatus::Inaccessible)?;
    let mut links = Vec::new();
    for entry in entries.flatten().take(MAX_ENTRIES) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !valid_file_name(&name) || !meta.is_file() || meta.len() > MAX_FILE {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let text = if bytes.starts_with(b"bplist") {
            std::process::Command::new("/usr/bin/plutil")
                .args(["-convert", "xml1", "-o", "-", "--"])
                .arg(entry.path())
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
        } else {
            String::from_utf8(bytes).ok()
        };
        if let Some(link) = text.and_then(|t| parse_link(&name, &t)) {
            links.push(DirectoryLink {
                name,
                url: link.url,
                title: link.title,
            });
        }
    }
    Ok(links)
}

/// Syncs every bound folder now, or pauses them while Bay's kill switch has them off.
pub fn sync_all(shell: &Entity<Shell>, cx: &mut App) {
    let ids: Vec<String> = cx
        .try_global::<SharedFolders>()
        .map(|s| s.bindings.keys().cloned().collect())
        .unwrap_or_default();
    for id in ids {
        sync(shell, &id, cx);
    }
}

/// Syncs one folder now (syncFolder).
pub fn sync(shell: &Entity<Shell>, folder_id: &str, cx: &mut App) {
    let Some(binding) = cx
        .try_global::<SharedFolders>()
        .and_then(|s| s.bindings.get(folder_id).cloned())
    else {
        return;
    };
    let set_status = |status: FolderStatus, cx: &mut App| {
        cx.global_mut::<SharedFolders>()
            .status
            .insert(folder_id.to_owned(), status);
    };
    if crate::kill_switches::off("sharedFolders") {
        return set_status(FolderStatus::Paused, cx);
    }
    let files = match read_dir(&binding.path) {
        Ok(files) => files,
        Err(status) => return set_status(status, cx),
    };
    let tabs = folder_tabs(&shell.read(cx).store, folder_id);
    let format = LinkFormat::native();
    let plan = plan_sync(&binding.known, &files, &tabs, format);
    let mut known = plan.known.clone();
    if plan.changes() {
        let dir = Path::new(&binding.path);
        for file in &plan.write_files {
            if valid_file_name(&file.name) {
                let link = bay_runtime::sharing::folders::Link {
                    url: file.url.clone(),
                    title: file.title.clone(),
                };
                let _ = std::fs::write(dir.join(&file.name), link_text(&link, format));
            }
        }
        for name in &plan.remove_files {
            let path = dir.join(name);
            if valid_file_name(name) && path.exists() {
                crate::platform::files::file_action(
                    crate::platform::files::FileAction::Trash,
                    &path.to_string_lossy(),
                );
            }
        }
        let changes = SharedLinkChanges {
            add: plan
                .add_tabs
                .iter()
                .map(|f| (f.url.clone(), f.title.clone()))
                .collect(),
            remove: plan.remove_tabs.clone(),
            update: plan.update_tabs.clone(),
        };
        let folder = folder_id.to_owned();
        let mut added = Vec::new();
        crate::app::update_store(shell, cx, |b| {
            added = b.apply_shared_links(&folder, changes)
        });
        for (file, tab) in plan.add_tabs.iter().zip(added) {
            known.insert(
                file.name.clone(),
                bay_runtime::sharing::folders::KnownLink {
                    url: file.url.clone(),
                    title: file.title.clone(),
                    tab_id: tab,
                },
            );
        }
    }
    let tabs = signature(&folder_tabs(&shell.read(cx).store, folder_id));
    let state = cx.global_mut::<SharedFolders>();
    if let Some(b) = state.bindings.get_mut(folder_id) {
        b.known = known;
    }
    save(&state.bindings);
    state
        .seen
        .insert(folder_id.to_owned(), (tabs, modified(&binding.path)));
    set_status(FolderStatus::Synced, cx);
}

/// Binds the folder to the directory and syncs it (bind).
pub fn bind(shell: &Entity<Shell>, folder_id: &str, path: &str, cx: &mut App) {
    start(shell, cx);
    let name = Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    let state = cx.global_mut::<SharedFolders>();
    state.bindings.insert(
        folder_id.to_owned(),
        Binding {
            path: path.to_owned(),
            name,
            known: BTreeMap::new(),
        },
    );
    state
        .status
        .insert(folder_id.to_owned(), FolderStatus::Syncing);
    save(&state.bindings);
    watch(cx);
    sync(shell, folder_id, cx);
}

/// Stop Keeping in Shared Folder (unbind): the folder and its directory stay as they are.
pub fn unbind(folder_id: &str, cx: &mut App) {
    let Some(state) = cx.try_global::<SharedFolders>() else {
        return;
    };
    if !state.bindings.contains_key(folder_id) {
        return;
    }
    let state = cx.global_mut::<SharedFolders>();
    state.bindings.remove(folder_id);
    state.status.remove(folder_id);
    state.seen.remove(folder_id);
    state.soon.remove(folder_id);
    save(&state.bindings);
    watch(cx);
}

/// The folder menu's items for it (sharedFolderItems).
pub fn menu_items(folder_id: &str, cx: &App) -> Vec<MenuItem> {
    let state = cx.try_global::<SharedFolders>();
    let Some(binding) = state.and_then(|s| s.bindings.get(folder_id)) else {
        return vec![
            MenuItem::action("shared:keep", "Keep in a Shared Folder…").symbol("person.2"),
        ];
    };
    let status = state
        .and_then(|s| s.status.get(folder_id).copied())
        .unwrap_or(FolderStatus::Syncing);
    let missing = matches!(status, FolderStatus::Missing | FolderStatus::Inaccessible);
    vec![
        MenuItem::submenu(
            status_title(status, &binding.name),
            vec![
                MenuItem::action("shared:show", "Show in Finder")
                    .symbol("folder")
                    .enabled(!missing),
                MenuItem::action("shared:invite", "Invite People…")
                    .symbol("person.crop.circle.badge.plus")
                    .enabled(!missing),
                MenuItem::action("shared:sync", "Sync Now").symbol("arrow.triangle.2.circlepath"),
                MenuItem::separator(),
                MenuItem::action("shared:stop", "Stop Keeping in Shared Folder")
                    .symbol("xmark.circle"),
            ],
        )
        .symbol(if missing {
            "folder.badge.questionmark"
        } else {
            "person.2"
        }),
    ]
}

/// A choice from those items (runSharedFolderItem).
pub fn run_menu(
    shell: &Entity<Shell>,
    window_id: &str,
    folder_id: &str,
    choice: &str,
    cx: &mut App,
) {
    match choice {
        "shared:keep" => {
            let parent = crate::platform::services::ServiceParent::capture(cx, Some(window_id));
            let (shell, folder_id) = (shell.clone(), folder_id.to_owned());
            crate::platform::answer(
                cx,
                |done| crate::platform::files::choose_folder(parent, done),
                move |path, cx| {
                    if let Some(path) = path {
                        bind(&shell, &folder_id, &path, cx);
                    }
                },
            );
        }
        "shared:show" => {
            if let Some(b) = cx
                .try_global::<SharedFolders>()
                .and_then(|s| s.bindings.get(folder_id))
            {
                crate::platform::files::file_action(
                    crate::platform::files::FileAction::Reveal,
                    &b.path,
                );
            }
        }
        "shared:invite" => invite(shell, folder_id, cx),
        "shared:sync" => sync(shell, folder_id, cx),
        "shared:stop" => unbind(folder_id, cx),
        _ => {}
    }
}

/// Invite People…: the folder in the share sheet, where iCloud Drive's Collaborate invites people to it
/// (inviteToSharedFolder).
pub fn invite(shell: &Entity<Shell>, folder_id: &str, cx: &mut App) {
    let Some(path) = cx
        .try_global::<SharedFolders>()
        .and_then(|s| s.bindings.get(folder_id))
        .map(|b| b.path.clone())
    else {
        return;
    };
    if let Some(window) = shell.read(cx).store.resolve_window_id(None) {
        super::sheet::share_folder(&path, &window);
    }
}

/// The bound folders and their status, for the dev harness.
pub fn describe(cx: &App) -> serde_json::Value {
    let Some(state) = cx.try_global::<SharedFolders>() else {
        return serde_json::json!({});
    };
    state
        .bindings
        .iter()
        .map(|(id, b)| {
            let status = state
                .status
                .get(id)
                .copied()
                .unwrap_or(FolderStatus::Syncing);
            (
                id.clone(),
                serde_json::json!({
                    "path": b.path,
                    "name": b.name,
                    "status": format!("{status:?}"),
                    "files": b.known.keys().collect::<Vec<_>>(),
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}
