//! Folders that stay shared (lib/sharedFolderService.ts, ios/SharedFoldersModule.swift): a pinned folder bound to a
//! directory of link files the person picked. The bindings and what both sides held after the last sync are
//! shared-folders.json (this Mac's own). The directories are watched (swift/Sharing.swift): a folder whose directory or
//! tabs changed syncs once things settle. The plan is bay-runtime's (sharing::folders), the files are read and written
//! here, a removed one goes to the Trash.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use crate::platform::services;

use bay_runtime::sharing::folders::{
    BINDINGS, Binding, FolderStatus, LinkFormat, SyncPlan, bindings_json, folder_tabs,
    parse_bindings, plan_sync, signature, status_title, valid_file_name,
};
use bay_state::DataDir;
use bay_state::store::SharedLinkChanges;
use bay_widgets::MenuItem;
use gpui::{App, Entity, Global};

use crate::app::Shell;

#[path = "folders_io.rs"]
mod io;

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
    /// A folder has at most one disk operation in flight. Rebinding invalidates its completion.
    syncing: HashMap<String, Rc<()>>,
    again: HashSet<String>,
}

impl Global for SharedFolders {}

struct SyncSnapshot {
    binding: Binding,
    tabs: String,
    ticket: Rc<()>,
}

fn data_dir() -> Option<DataDir> {
    crate::app::data_dir()
}

fn save(bindings: &BTreeMap<String, Binding>) -> bool {
    let Some(dir) = data_dir() else {
        return false;
    };
    match dir.write(BINDINGS, &bindings_json(bindings)) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("bay: shared-folders.json couldn't be written: {e}");
            false
        }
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

/// The folders bound now.
fn bound_ids(cx: &App) -> Vec<String> {
    cx.try_global::<SharedFolders>()
        .map(|s| s.bindings.keys().cloned().collect())
        .unwrap_or_default()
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
    let ids = bound_ids(cx);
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

/// Syncs every bound folder now, or pauses them while Bay's kill switch has them off.
pub fn sync_all(shell: &Entity<Shell>, cx: &mut App) {
    let ids = bound_ids(cx);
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
    if cx.global::<SharedFolders>().syncing.contains_key(folder_id) {
        cx.global_mut::<SharedFolders>()
            .again
            .insert(folder_id.to_owned());
        return;
    }
    if crate::kill_switches::off("sharedFolders") {
        return set_status(FolderStatus::Paused, cx);
    }
    let files = match io::read_dir(&binding.path, &binding.known) {
        Ok(files) => files,
        Err(status) => return set_status(status, cx),
    };
    let tabs = folder_tabs(&shell.read(cx).store, folder_id);
    let before = signature(&tabs);
    let format = LinkFormat::native();
    let plan = plan_sync(&binding.known, &files, &tabs, format);
    if plan.remove_files.iter().any(|name| !valid_file_name(name))
        || io::write_files(Path::new(&binding.path), &plan.write_files, format).is_err()
    {
        return set_status(FolderStatus::Inaccessible, cx);
    }
    let ticket = Rc::new(());
    cx.global_mut::<SharedFolders>()
        .syncing
        .insert(folder_id.to_owned(), ticket.clone());
    set_status(FolderStatus::Syncing, cx);
    let snapshot = SyncSnapshot {
        binding,
        tabs: before,
        ticket,
    };
    if plan.remove_files.is_empty() {
        return finish_sync(shell, folder_id, &snapshot, plan, true, cx);
    }
    let (shell, folder) = (shell.clone(), folder_id.to_owned());
    cx.spawn(async move |cx| {
        let mut ok = true;
        for name in &plan.remove_files {
            let current = cx.update(|cx| sync_current(&shell, &folder, &snapshot, cx));
            if !current {
                ok = false;
                break;
            }
            let path = Path::new(&snapshot.binding.path).join(name);
            if !path.exists() {
                continue;
            }
            let (tx, rx) = futures::channel::oneshot::channel();
            crate::platform::files::perform(
                crate::platform::files::FileAction::Trash,
                &path.to_string_lossy(),
                move |ok| {
                    let _ = tx.send(ok);
                },
            );
            if !matches!(rx.await, Ok(true)) {
                ok = false;
                break;
            }
        }
        cx.update(|cx| finish_sync(&shell, &folder, &snapshot, plan, ok, cx));
    })
    .detach();
}

fn sync_current(shell: &Entity<Shell>, folder: &str, snapshot: &SyncSnapshot, cx: &App) -> bool {
    cx.try_global::<SharedFolders>().is_some_and(|state| {
        state.bindings.get(folder) == Some(&snapshot.binding)
            && state
                .syncing
                .get(folder)
                .is_some_and(|current| Rc::ptr_eq(current, &snapshot.ticket))
    }) && shell.read(cx).store.pinned_folders.contains_key(folder)
        && signature(&folder_tabs(&shell.read(cx).store, folder)) == snapshot.tabs
        && !crate::kill_switches::off("sharedFolders")
}

/// The baseline advances only after the disk answered and the original plan still owns this binding.
fn finish_sync(
    shell: &Entity<Shell>,
    folder: &str,
    snapshot: &SyncSnapshot,
    plan: SyncPlan,
    ok: bool,
    cx: &mut App,
) {
    let owns = cx
        .global::<SharedFolders>()
        .syncing
        .get(folder)
        .is_some_and(|current| Rc::ptr_eq(current, &snapshot.ticket));
    if !owns {
        return;
    }
    let current = sync_current(shell, folder, snapshot, cx);
    cx.global_mut::<SharedFolders>().syncing.remove(folder);
    let again = cx.global_mut::<SharedFolders>().again.remove(folder);
    if !current {
        if cx.global::<SharedFolders>().bindings.contains_key(folder) {
            soon(shell, folder, cx);
        }
        return;
    }
    if !ok {
        cx.global_mut::<SharedFolders>()
            .status
            .insert(folder.to_owned(), FolderStatus::Inaccessible);
        return;
    }
    let mut known = plan.known;
    if !(plan.add_tabs.is_empty() && plan.remove_tabs.is_empty() && plan.update_tabs.is_empty()) {
        let changes = SharedLinkChanges {
            add: plan
                .add_tabs
                .iter()
                .map(|f| (f.url.clone(), f.title.clone()))
                .collect(),
            remove: plan.remove_tabs,
            update: plan.update_tabs,
        };
        let mut added = Vec::new();
        crate::app::update_store(shell, cx, |b| added = b.apply_shared_links(folder, changes));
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
    let tabs = signature(&folder_tabs(&shell.read(cx).store, folder));
    let mut bindings = cx.global::<SharedFolders>().bindings.clone();
    if let Some(binding) = bindings.get_mut(folder) {
        binding.known = known;
    }
    if !save(&bindings) {
        cx.global_mut::<SharedFolders>()
            .status
            .insert(folder.to_owned(), FolderStatus::Inaccessible);
        return;
    }
    let state = cx.global_mut::<SharedFolders>();
    state.bindings = bindings;
    state
        .seen
        .insert(folder.to_owned(), (tabs, modified(&snapshot.binding.path)));
    state.status.insert(folder.to_owned(), FolderStatus::Synced);
    if again {
        soon(shell, folder, cx);
    }
}

/// Binds the folder to the directory and syncs it (bind).
pub fn bind(shell: &Entity<Shell>, folder_id: &str, path: &str, cx: &mut App) {
    start(shell, cx);
    let name = Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    let state = cx.global_mut::<SharedFolders>();
    state.syncing.remove(folder_id);
    state.again.remove(folder_id);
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
    state.syncing.remove(folder_id);
    state.again.remove(folder_id);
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
