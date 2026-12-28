//! Folders that stay shared (lib/sharedFolderService.ts, ios/SharedFoldersModule.swift): a pinned folder bound to a
//! directory of link files the person picked. The bindings and what both sides held after the last sync are
//! shared-folders.json (this Mac's own). The directories are watched (swift/Sharing.swift): a folder whose directory or
//! tabs changed syncs once things settle. The plan is bay-runtime's (sharing::folders), the files are read and written
//! here, a removed one goes to the Trash.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use bay_platform::services;

use bay_runtime::sharing::folders::{
    BINDINGS, Binding, FolderStatus, LinkFormat, SyncPlan, bindings_json, folder_tabs,
    load_bindings, plan_sync, signature, status_title, valid_file_name,
};
use bay_state::store::SharedLinkChanges;
use bay_state::{DataDir, SaveError};
use bay_widgets::MenuItem;
use gpui::{App, Global};

use crate::Host;
use bay_host::HostExt;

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
    /// Folders the person stopped sharing while the bindings couldn't be saved: they stay bound and don't sync, and go
    /// with the next save that works.
    stopped: HashSet<String>,
    /// The bindings couldn't be read, so none are written.
    unreadable: bool,
}

impl Global for SharedFolders {}

struct SyncSnapshot {
    binding: Binding,
    tabs: String,
    ticket: Rc<()>,
}

fn data_dir() -> Option<DataDir> {
    bay_platform::data_dir()
}

/// Writes these bindings, less the stopped ones, then takes them on. What's in memory and in the document changes
/// together or not at all.
fn save(mut bindings: BTreeMap<String, Binding>, cx: &mut App) -> Result<(), NotSaved> {
    let state = cx.default_global::<SharedFolders>();
    if state.unreadable {
        return Err(NotSaved::Refused);
    }
    bindings.retain(|id, _| !state.stopped.contains(id));
    let dir = data_dir().ok_or(NotSaved::NoFolder)?;
    dir.write(BINDINGS, &bindings_json(&bindings))
        .map_err(|error| NotSaved::Failed(SaveError::Failed(error)))?;
    state.bindings = bindings;
    state.stopped.clear();
    Ok(())
}

pub(super) enum NotSaved {
    NoFolder,
    Refused,
    Failed(SaveError),
}

impl NotSaved {
    fn tell(&self, title: &'static str, cx: &mut App) {
        match self {
            Self::NoFolder => {}
            Self::Refused => bay_host::save_refused(BINDINGS, title, cx),
            Self::Failed(error) => bay_host::not_saved(BINDINGS, title, error, cx),
        }
    }
}

/// Reads the bindings and keeps the bound folders in step while the app runs (startSharedFolders): their
/// directories watched, their tabs followed.
pub fn start(host: &Host, cx: &mut App) {
    if cx.try_global::<SharedFolders>().is_some_and(|s| s.started) {
        return;
    }
    let loaded = data_dir().map_or_else(|| Ok(BTreeMap::new()), |dir| load_bindings(&dir));
    if let Err(error) = &loaded {
        eprintln!("bay: shared folders don't sync until restart: {error}");
        bay_host::document_unreadable(BINDINGS, cx);
    }
    let state = cx.default_global::<SharedFolders>();
    state.started = true;
    state.unreadable = loaded.is_err();
    state.bindings = loaded.unwrap_or_default();
    let ids: Vec<String> = state.bindings.keys().cloned().collect();
    watch(cx);
    for id in ids {
        cx.global_mut::<SharedFolders>()
            .status
            .insert(id.clone(), FolderStatus::Syncing);
        sync(host, &id, cx);
    }
    let (to, mut changed) = futures::channel::mpsc::unbounded::<String>();
    services::subscribe("sharing", move |name, payload| {
        if let Some(path) = payload.get("path").and_then(|p| p.as_str())
            && name == "sharing.folderChanged"
        {
            let _ = to.unbounded_send(path.to_owned());
        }
    });
    let watched = host.clone();
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(path) = changed.next().await {
            cx.update(|cx| directory_changed(&watched, &path, cx));
        }
    })
    .detach();
    let observed = host.clone();
    host.subscribe(cx, Box::new(move |cx| tabs_changed(&observed, cx)))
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
fn soon(host: &Host, folder_id: &str, cx: &mut App) {
    let (host, id) = (host.clone(), folder_id.to_owned());
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLE).await;
        cx.update(|cx| {
            cx.global_mut::<SharedFolders>().soon.remove(&id);
            sync(&host, &id, cx);
        });
    });
    cx.global_mut::<SharedFolders>()
        .soon
        .insert(folder_id.to_owned(), task);
}

/// A watched directory changed: its folders sync soon.
fn directory_changed(host: &Host, path: &str, cx: &mut App) {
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
        soon(host, &id, cx);
    }
}

/// The store changed: a folder gone is unbound, one whose tabs changed since its last sync syncs soon.
fn tabs_changed(host: &Host, cx: &mut App) {
    let ids = bound_ids(cx);
    for id in ids {
        let (tabs, exists) = {
            let b = host.store(cx);
            (
                signature(&folder_tabs(b, &id)),
                b.pinned_folders.contains_key(&id),
            )
        };
        let state = cx.global::<SharedFolders>();
        if state.stopped.contains(&id) {
            continue;
        }
        if !exists {
            let _ = unbind(&id, cx);
            continue;
        }
        if state.seen.get(&id).map(|(t, _)| t) != Some(&tabs) && !state.soon.contains_key(&id) {
            soon(host, &id, cx);
        }
    }
}

/// Syncs every bound folder now, or pauses them while Bay's kill switch has them off.
pub fn sync_all(host: &Host, cx: &mut App) {
    let ids = bound_ids(cx);
    for id in ids {
        sync(host, &id, cx);
    }
}

/// Syncs one folder now (syncFolder).
pub(crate) fn sync(host: &Host, folder_id: &str, cx: &mut App) {
    let Some(binding) = cx
        .try_global::<SharedFolders>()
        .and_then(|s| s.bindings.get(folder_id).cloned())
    else {
        return;
    };
    if cx.global::<SharedFolders>().stopped.contains(folder_id) {
        return;
    }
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
    if host.shared_folders_off() {
        return set_status(FolderStatus::Paused, cx);
    }
    let directory = match io::read_dir(&binding.path, &binding.known) {
        Ok(directory) => directory,
        Err(status) => return set_status(status, cx),
    };
    let tabs = folder_tabs(host.store(cx), folder_id);
    let before = signature(&tabs);
    let plan = plan_sync(
        &binding.known,
        &directory.links,
        &tabs,
        LinkFormat::native(),
        &directory.others,
    );
    if plan.remove_files.iter().any(|name| !valid_file_name(name))
        || io::write_files(Path::new(&binding.path), &plan.write_files).is_err()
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
        return finish_sync(host, folder_id, &snapshot, plan, Pass::Done, cx);
    }
    let (host, folder) = (host.clone(), folder_id.to_owned());
    cx.spawn(async move |cx| {
        let mut pass = Pass::Done;
        let root = Path::new(&snapshot.binding.path);
        let removed = directory
            .links
            .iter()
            .filter(|file| plan.remove_files.contains(&file.name));
        for file in removed {
            let current = cx.update(|cx| sync_current(&host, &folder, &snapshot, cx));
            if !current {
                pass = Pass::Overtaken;
                break;
            }
            match io::since_read(root, file) {
                io::SinceRead::Same => {}
                io::SinceRead::Gone => continue,
                // Someone changed it since: the next pass brings that in.
                io::SinceRead::Changed => {
                    pass = Pass::Overtaken;
                    break;
                }
            }
            let path = root.join(&file.name);
            let (tx, rx) = futures::channel::oneshot::channel();
            bay_platform::files::perform(
                bay_platform::files::FileAction::Trash,
                &path.to_string_lossy(),
                move |ok| {
                    let _ = tx.send(ok);
                },
            );
            if !matches!(rx.await, Ok(true)) {
                pass = Pass::Failed;
                break;
            }
        }
        cx.update(|cx| finish_sync(&host, &folder, &snapshot, plan, pass, cx));
    })
    .detach();
}

/// How a sync's work on the disk ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Done,
    Failed,
    /// The folder, its tabs or a file changed meanwhile: it's planned again.
    Overtaken,
}

fn sync_current(host: &Host, folder: &str, snapshot: &SyncSnapshot, cx: &App) -> bool {
    cx.try_global::<SharedFolders>().is_some_and(|state| {
        state.bindings.get(folder) == Some(&snapshot.binding)
            && state
                .syncing
                .get(folder)
                .is_some_and(|current| Rc::ptr_eq(current, &snapshot.ticket))
    }) && host.store(cx).pinned_folders.contains_key(folder)
        && signature(&folder_tabs(host.store(cx), folder)) == snapshot.tabs
        && !host.shared_folders_off()
}

/// The baseline advances only after the disk answered and the original plan still owns this binding.
fn finish_sync(
    host: &Host,
    folder: &str,
    snapshot: &SyncSnapshot,
    plan: SyncPlan,
    pass: Pass,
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
    let current = pass != Pass::Overtaken && sync_current(host, folder, snapshot, cx);
    cx.global_mut::<SharedFolders>().syncing.remove(folder);
    let again = cx.global_mut::<SharedFolders>().again.remove(folder);
    if !current {
        if cx.global::<SharedFolders>().bindings.contains_key(folder) {
            soon(host, folder, cx);
        }
        return;
    }
    if pass == Pass::Failed {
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
        host.edit(cx, |b| added = b.apply_shared_links(folder, changes));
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
    let tabs = signature(&folder_tabs(host.store(cx), folder));
    let mut bindings = cx.global::<SharedFolders>().bindings.clone();
    if let Some(binding) = bindings.get_mut(folder) {
        binding.known = known;
    }
    if save(bindings, cx).is_err() {
        cx.global_mut::<SharedFolders>()
            .status
            .insert(folder.to_owned(), FolderStatus::Inaccessible);
        return;
    }
    let state = cx.global_mut::<SharedFolders>();
    state
        .seen
        .insert(folder.to_owned(), (tabs, modified(&snapshot.binding.path)));
    state.status.insert(folder.to_owned(), FolderStatus::Synced);
    if again {
        soon(host, folder, cx);
    }
}

/// Binds the folder to the directory and syncs it (bind).
pub(crate) fn bind(host: &Host, folder_id: &str, path: &str, cx: &mut App) {
    start(host, cx);
    let name = Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    let state = cx.global_mut::<SharedFolders>();
    let stopped = state.stopped.remove(folder_id);
    let mut bindings = state.bindings.clone();
    bindings.insert(
        folder_id.to_owned(),
        Binding {
            path: path.to_owned(),
            name,
            known: BTreeMap::new(),
        },
    );
    if let Err(error) = save(bindings, cx) {
        if stopped {
            cx.global_mut::<SharedFolders>()
                .stopped
                .insert(folder_id.to_owned());
        }
        return error.tell("Couldn’t share this folder", cx);
    }
    let state = cx.global_mut::<SharedFolders>();
    state.syncing.remove(folder_id);
    state.again.remove(folder_id);
    state
        .status
        .insert(folder_id.to_owned(), FolderStatus::Syncing);
    watch(cx);
    sync(host, folder_id, cx);
}

/// Stop Keeping in Shared Folder (unbind): the folder and its directory stay as they are. When that can't be saved the
/// folder stays bound, and doesn't sync again while Bay is open.
pub(super) fn unbind(folder_id: &str, cx: &mut App) -> Result<(), NotSaved> {
    if !bound_ids(cx).iter().any(|id| id == folder_id) {
        return Ok(());
    }
    let state = cx.global_mut::<SharedFolders>();
    state.syncing.remove(folder_id);
    state.again.remove(folder_id);
    state.seen.remove(folder_id);
    state.soon.remove(folder_id);
    state.stopped.insert(folder_id.to_owned());
    state
        .status
        .insert(folder_id.to_owned(), FolderStatus::Stopped);
    let bindings = state.bindings.clone();
    save(bindings, cx)?;
    cx.global_mut::<SharedFolders>().status.remove(folder_id);
    watch(cx);
    Ok(())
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
                MenuItem::action("shared:show", bay_runtime::downloads::show_file_title())
                    .symbol("folder")
                    .enabled(!missing),
                MenuItem::action("shared:invite", "Invite People…")
                    .symbol("person.crop.circle.badge.plus")
                    .enabled(!missing),
                MenuItem::action("shared:sync", "Sync Now")
                    .symbol("arrow.triangle.2.circlepath")
                    .enabled(status != FolderStatus::Stopped),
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
pub fn run_menu(host: &Host, window_id: &str, folder_id: &str, choice: &str, cx: &mut App) {
    match choice {
        "shared:keep" => {
            let parent = bay_platform::services::ServiceParent::capture(cx, Some(window_id));
            let (host, folder_id) = (host.clone(), folder_id.to_owned());
            bay_platform::answer(
                cx,
                |done| bay_platform::files::choose_folder(parent, done),
                move |path, cx| {
                    if let Some(path) = path {
                        bind(&host, &folder_id, &path, cx);
                    }
                },
            );
        }
        "shared:show" => {
            if let Some(b) = cx
                .try_global::<SharedFolders>()
                .and_then(|s| s.bindings.get(folder_id))
            {
                bay_platform::files::file_action(bay_platform::files::FileAction::Reveal, &b.path);
            }
        }
        "shared:invite" => invite(host, folder_id, cx),
        "shared:sync" => sync(host, folder_id, cx),
        "shared:stop" => {
            if let Err(error) = unbind(folder_id, cx) {
                error.tell("Sharing stopped, but only until Bay restarts", cx);
            }
        }
        _ => {}
    }
}

/// Invite People…: the folder in the share sheet, where iCloud Drive's Collaborate invites people to it
/// (inviteToSharedFolder).
pub(crate) fn invite(host: &Host, folder_id: &str, cx: &mut App) {
    let Some(path) = cx
        .try_global::<SharedFolders>()
        .and_then(|s| s.bindings.get(folder_id))
        .map(|b| b.path.clone())
    else {
        return;
    };
    if let Some(window) = host.store(cx).resolve_window_id(None) {
        bay_parts::share::share_folder(&path, &window);
    }
}

/// The bound folders and their status, for the dev harness.
pub(crate) fn describe(cx: &App) -> serde_json::Value {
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
