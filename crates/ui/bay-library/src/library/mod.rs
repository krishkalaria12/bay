//! The Library (components/library): media, downloads, Easels, spaces, Boosts and archived tabs, as a page
//! (bay://library) or in the sidebar (Settings › General › Open Library in). Its documents (library.json, boosts.json)
//! are read the first time it shows and written back after every change; bay-runtime's library holds the logic.

mod button;
mod images;
mod page;
mod recent;
mod sections;
mod sidebar;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bay_runtime::library::boosts::BoostsDoc;
use bay_runtime::library::doc::{CaptureSource, LibraryMedia, file_name_of};
use bay_runtime::library::lists::{fits_sidebar, public_window};
use bay_runtime::library::{LibraryData, Section, section_of};
use bay_state::{Browser, DataDir};
use bay_widgets::MenuItem;
use gpui::{App, Entity, Global};

use crate::Host;
use bay_host::HostExt;
use bay_runtime::prompts::dialog::{ConfirmOptions, PromptOptions};

pub use button::library_button;
pub use page::LibraryPage;
pub use sidebar::{
    LibrarySidebar, close as close_sidebar, preview as preview_sidebar, show as show_sidebar,
    shown as shown_sidebar, sidebar_section,
};

/// The Library's documents as the app has them, and the section each window's sidebar shows it at (sidebarState.ts):
/// a window without one shows its tabs.
#[derive(Default)]
pub struct LibraryState {
    loaded: bool,
    pub data: LibraryData,
    /// Why library.json couldn't be read: nothing is written until it's fixed.
    pub error: Option<String>,
    pub boosts: BoostsDoc,
    pub boosts_error: Option<String>,
    pub sidebars: HashMap<String, Section>,
    /// Each window's Library sidebar view, made the first time it shows.
    views: HashMap<String, Entity<LibrarySidebar>>,
}

impl Global for LibraryState {}

fn data_dir() -> Option<DataDir> {
    bay_platform::data_dir()
}

/// Reads the documents the first time the Library shows (startLibrary).
pub fn start(cx: &mut App) {
    if cx.try_global::<LibraryState>().is_some_and(|s| s.loaded) {
        return;
    }
    fn loaded<T: Default, E: std::fmt::Display>(
        read: Option<Result<T, E>>,
        what: &str,
    ) -> (T, Option<String>) {
        match read {
            Some(Err(e)) => (T::default(), Some(format!("Couldn’t read {what}: {e}"))),
            Some(Ok(doc)) => (doc, None),
            None => (T::default(), None),
        }
    }
    let dir = data_dir();
    let (data, error) = loaded(dir.as_ref().map(LibraryData::load), "Library");
    let (boosts, boosts_error) = loaded(dir.as_ref().map(BoostsDoc::load), "Boosts");
    let state = cx.default_global::<LibraryState>();
    state.loaded = true;
    state.data = data;
    state.error = error;
    state.boosts = boosts;
    state.boosts_error = boosts_error;
    bay_platform::boosts::set_boosts(&bay_runtime::boosts::engine_boosts(&state.boosts.0));
}

pub fn state(cx: &App) -> Option<&LibraryState> {
    cx.try_global::<LibraryState>()
}

/// Changes the Library's document and writes it back; nothing changes while it couldn't be read.
pub fn change(cx: &mut App, edit: impl FnOnce(&mut LibraryData) -> bool) -> bool {
    start(cx);
    let state = cx.global_mut::<LibraryState>();
    if state.error.is_some() || !edit(&mut state.data) {
        return false;
    }
    if let Some(dir) = data_dir()
        && let Err(e) = state.data.save(&dir)
    {
        eprintln!("bay: library.json couldn’t be written: {e}");
    }
    cx.refresh_windows();
    true
}

/// Commit a drop in one write, including a fresh capture's Media entry. Keep the
/// original document if saving fails so the user can safely retry the drop.
pub fn save_drop(cx: &mut App, edit: impl FnOnce(&mut LibraryData) -> bool) -> bool {
    start(cx);
    let Some(dir) = data_dir() else { return false };
    let state = cx.global_mut::<LibraryState>();
    if state.error.is_some() {
        return false;
    }
    let mut next = state.data.clone();
    if !edit(&mut next) || next.save(&dir).is_err() {
        return false;
    }
    state.data = next;
    cx.refresh_windows();
    true
}

/// Changes Boosts' document and writes it back (the Boosts service's save).
pub fn change_boosts(cx: &mut App, edit: impl FnOnce(&mut BoostsDoc) -> bool) {
    start(cx);
    let state = cx.global_mut::<LibraryState>();
    if state.boosts_error.is_some() || !edit(&mut state.boosts) {
        return;
    }
    if let Some(dir) = data_dir()
        && let Err(e) = state.boosts.save(&dir)
    {
        eprintln!("bay: boosts.json couldn’t be written: {e}");
    }
    bay_platform::boosts::set_boosts(&bay_runtime::boosts::engine_boosts(&state.boosts.0));
    cx.refresh_windows();
}

/// Commits a synced edit before exposing it to local editors and the engine.
pub fn sync_boosts(cx: &mut App, edit: bay_sync_engine::BoostsWork) -> bool {
    start(cx);
    let Some(dir) = data_dir() else { return false };
    let state = cx.global_mut::<LibraryState>();
    if state.boosts_error.is_some() {
        return false;
    }
    let mut next = state.boosts.clone();
    if !edit(&mut next.0) || next.save(&dir).is_err() {
        return false;
    }
    state.boosts = next;
    bay_platform::boosts::set_boosts(&bay_runtime::boosts::engine_boosts(&state.boosts.0));
    cx.refresh_windows();
    true
}

/// The window a Library command acts in: the one given, else the frontmost; never a private one, which says so
/// (libraryWindow).
fn library_window(host: &Host, window_id: Option<&str>, cx: &mut App) -> Option<String> {
    let b = host.store(cx);
    let window = b.resolve_window_id(window_id)?;
    if public_window(b, &window) {
        return Some(window);
    }
    private_toast(&window, cx);
    None
}

/// A private window's Library command (libraryWindow): the Library is saved on this Mac.
fn private_toast(window_id: &str, cx: &mut App) {
    crate::show(
        cx,
        window_id,
        bay_host::Toast::new("books.vertical", "Open Library in a regular window")
            .message("Library and Easels are saved on this device."),
    );
}

/// Shows the Library (openLibrary): in the sidebar where it fits, else as a page.
pub fn open_library(host: &Host, window_id: Option<&str>, section: Option<&str>, cx: &mut App) {
    host.open_library(window_id, section, cx);
}

/// openLibrary on the store itself, for the commands that run inside the host's update.
pub fn open_library_in(b: &mut Browser, window_id: &str, section: Option<&str>, cx: &mut App) {
    if !public_window(b, window_id) {
        return private_toast(window_id, cx);
    }
    start(cx);
    if fits_sidebar(b, window_id) {
        let section = section
            .map(section_of)
            .or_else(|| sidebar_section(window_id, cx))
            .unwrap_or(Section::Media);
        sidebar::show(window_id, section, cx);
    } else {
        sidebar::close(window_id, cx);
        bay_runtime::library::actions::open_library_page(b, window_id, section);
    }
}

/// The Library as a page (openLibraryPage), out of the sidebar.
pub fn open_library_page(
    host: &Host,
    window_id: Option<&str>,
    section: Option<&str>,
    cx: &mut App,
) {
    let Some(w) = library_window(host, window_id, cx) else {
        return;
    };
    sidebar::close(&w, cx);
    start(cx);
    let section = section.map(str::to_owned);
    host.edit(cx, |b| {
        bay_runtime::library::actions::open_library_page(b, &w, section.as_deref())
    });
}

/// The Library button: shows the Library, or puts it away when the sidebar shows it (toggleLibrary).
pub fn toggle_library(host: &Host, window_id: &str, cx: &mut App) {
    if sidebar_section(window_id, cx).is_some() {
        sidebar::close(window_id, cx);
    } else {
        open_library(host, Some(window_id), None, cx);
    }
}

/// Opens an Easel in its pinned tab (openEasel).
pub(crate) fn open_easel(host: &Host, window_id: &str, id: &str, cx: &mut App) {
    let Some(w) = library_window(host, Some(window_id), cx) else {
        return;
    };
    let Some(title) = state(cx)
        .and_then(|s| s.data.easels.get(id))
        .map(|e| e.title.clone())
    else {
        return;
    };
    let id = id.to_owned();
    host.edit(cx, |b| {
        bay_runtime::library::actions::open_easel_tab(b, &w, &id, &title);
    });
}

fn new_id(host: &Host, prefix: &str, cx: &App) -> String {
    host.store(cx).new_id(prefix)
}

fn now(host: &Host, cx: &App) -> f64 {
    host.store(cx).now()
}

/// A new Easel in the window's space, opened (newEasel).
pub fn new_easel(host: &Host, window_id: &str, title: &str, cx: &mut App) -> Option<String> {
    let id = create_easel_in(host, window_id, title, cx)?;
    open_easel(host, window_id, &id, cx);
    Some(id)
}

/// An Easel's menu (easelMenu).
pub(crate) fn easel_menu(host: &Host, window_id: &str, id: &str, cx: &mut App) {
    let items = [
        MenuItem::action("open", "Open Easel"),
        MenuItem::action("rename", "Rename…"),
        MenuItem::action("duplicate", "Duplicate"),
        MenuItem::separator(),
        MenuItem::action("delete", "Delete Easel…"),
    ];
    let id = id.to_owned();
    crate::window_menu(
        host,
        window_id,
        items.into(),
        cx,
        move |host, window_id, choice, cx| {
            let id = id.as_str();
            if !state(cx).is_some_and(|s| s.data.easels.contains_key(id)) {
                return;
            };
            match choice {
                Some("open") => open_easel(host, window_id, id, cx),
                Some("rename") => {
                    let Some(title) = state(cx)
                        .and_then(|s| s.data.easels.get(id))
                        .map(|e| e.title.clone())
                    else {
                        return;
                    };
                    rename_easel(host, window_id, id, &title, cx);
                }
                Some("duplicate") => {
                    let (copy_id, at) = (new_id(host, "easel", cx), now(host, cx));
                    let ids: Vec<String> = state(cx)
                        .and_then(|s| s.data.easels.get(id))
                        .map(|e| e.items.iter().map(|_| new_id(host, "item", cx)).collect())
                        .unwrap_or_default();
                    let mut ids = ids.into_iter();
                    let copied = change(cx, |d| {
                        d.duplicate_easel(
                            id,
                            copy_id.clone(),
                            || ids.next().unwrap_or_default(),
                            at,
                        )
                        .is_some()
                    });
                    if copied {
                        open_easel(host, window_id, &copy_id, cx);
                    }
                }
                Some("delete") => remove_easel(host, window_id, id, cx),
                _ => {}
            }
        },
    );
}

/// Asks for the Easel's new name (renameEasel).
pub(crate) fn rename_easel(host: &Host, window_id: &str, id: &str, title: &str, cx: &mut App) {
    let options = PromptOptions::new("Rename Easel", "Rename")
        .value(title)
        .within(window_id);
    let (host, id) = (host.clone(), id.to_owned());
    bay_host::host(cx).prompt(
        options,
        cx,
        Box::new(move |next, cx| {
            let at = now(&host, cx);
            change(cx, |d| d.rename_easel(&id, &next, at));
        }),
    );
}

/// Deletes the Easel after asking, and closes its tabs (removeEasel).
pub(crate) fn remove_easel(host: &Host, window_id: &str, id: &str, cx: &mut App) {
    let Some(title) = state(cx)
        .and_then(|s| s.data.easels.get(id))
        .map(|e| e.title.clone())
    else {
        return;
    };
    let options = ConfirmOptions::new(
        &format!("Delete “{title}”?"),
        "This removes the Easel from Library. Saved media stays in Library.",
        "Delete",
    )
    .destructive()
    .within(window_id);
    let (host, id, window) = (host.clone(), id.to_owned(), window_id.to_owned());
    bay_host::host(cx).when_confirmed(
        options,
        cx,
        Box::new(move |cx| {
            let deleting = id.clone();
            crate::sharing::easels::before_delete(&id, &window, cx, move |ok, cx| {
                if ok && change(cx, |d| d.delete_easel(&deleting)) {
                    host.edit(cx, |b| {
                        let tabs = bay_runtime::library::actions::easel_tabs(b, &deleting);
                        b.close_tabs(&tabs);
                    });
                }
            });
        }),
    );
}

/// Where a copy saved to Downloads goes: `BAY_DOWNLOADS_DIR`, else ~/Downloads.
pub(crate) fn downloads_dir() -> Option<PathBuf> {
    std::env::var_os("BAY_DOWNLOADS_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join("Downloads")))
}

/// A name in the folder no file has yet: "Name.png", else "Name 2.png", …
pub fn free_path(dir: &Path, name: &str, ext: &str) -> PathBuf {
    bay_runtime::library::actions::available_path(dir, name, ext, Path::exists)
}

/// A copy of the image in Downloads (saveCaptureImage).
fn save_to_downloads(media: &LibraryMedia) -> Result<(), String> {
    let dir = downloads_dir().ok_or("The image couldn’t be saved to Downloads.")?;
    let ext = Path::new(&media.path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png");
    let name = media
        .name
        .strip_suffix(&format!(".{ext}"))
        .unwrap_or(&media.name);
    std::fs::copy(&media.path, free_path(&dir, name, ext))
        .map(|_| ())
        .map_err(|_| "The image couldn’t be saved to Downloads.".into())
}

/// Keeps a copy of the picture at `path` in the Library: its media, or None when it couldn't be kept.
pub fn keep_picture(
    b: &Browser,
    path: &str,
    name: &str,
    source: Option<CaptureSource>,
    cx: &mut App,
) -> Option<LibraryMedia> {
    let media = retain_picture(b, path, name, source)?;
    let kept = media.clone();
    change(cx, |data| {
        data.add_media(kept);
        true
    })
    .then_some(media)
}

/// A preview drop publishes the retained picture and its Easel item together.
pub fn drop_picture(
    b: &Browser,
    easel: &str,
    path: &str,
    name: &str,
    source: Option<CaptureSource>,
    cx: &mut App,
) -> bool {
    let Some(media) = retain_picture(b, path, name, source) else {
        return false;
    };
    let saved = save_drop(cx, |data| {
        data.add_media(media.clone());
        data.add_media_to_easel(easel, &media.id, b.new_id("item"), b.now())
    });
    if !saved {
        let _ = std::fs::remove_file(&media.path);
    }
    saved
}

fn retain_picture(
    b: &Browser,
    path: &str,
    name: &str,
    source: Option<CaptureSource>,
) -> Option<LibraryMedia> {
    let (path, width, height) = retain_image(path)?;
    Some(LibraryMedia {
        id: b.new_id("media"),
        name: name.to_owned(),
        path,
        width: f64::from(width).into(),
        height: f64::from(height).into(),
        created_at: b.now().into(),
        source,
    })
}

/// Takes a picture `keep_picture` kept back out, unless an Easel has it.
pub fn forget_picture(media: &LibraryMedia, cx: &mut App) {
    let removed = change(cx, |data| {
        let placed = data.easels.values().any(|easel| {
            easel
                .items
                .iter()
                .any(|item| item.path.as_deref() == Some(media.path.as_str()))
        });
        !placed && data.media.shift_remove(&media.id).is_some()
    });
    if removed {
        let _ = std::fs::remove_file(&media.path);
    }
}

/// Copies an image into the Library's own folder as a PNG (EaselFiles.retain): its path and size.
pub(crate) fn retain_image(path: &str) -> Option<(String, u32, u32)> {
    let image = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let dir = data_dir()?.root().join("Library Media");
    std::fs::create_dir_all(&dir).ok()?;
    let target = free_path(&dir, &format!("{:016x}", rand_id()), "png");
    image
        .save_with_format(&target, image::ImageFormat::Png)
        .ok()?;
    Some((
        target.to_string_lossy().into_owned(),
        image.width(),
        image.height(),
    ))
}

fn rand_id() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.finish()
}

/// Import Images…: the chosen files kept in the Library; a toast says how many couldn't be.
pub(crate) fn import_media(host: &Host, window_id: &str, cx: &mut App) {
    if library_window(host, Some(window_id), cx).is_none() {
        return;
    }
    let parent = bay_platform::services::ServiceParent::capture(cx, Some(window_id));
    let (host, window_id) = (host.clone(), window_id.to_owned());
    bay_platform::answer(
        cx,
        |done| bay_platform::files::choose_files(parent, done),
        move |files, cx| {
            let failed = import_media_files(&host, &window_id, files, cx);
            if failed == 0 {
                return;
            }
            let files = if failed == 1 {
                "One file".to_owned()
            } else {
                format!("{failed} files")
            };
            let toast = bay_host::Toast::plain("Couldn’t import images").message(format!(
                "{files} couldn’t be imported. Choose image files that are on this device."
            ));
            crate::show(cx, &window_id, toast);
        },
    );
}

/// The chosen files kept in the Library; how many couldn't be.
fn import_media_files(host: &Host, window_id: &str, files: Vec<String>, cx: &mut App) -> usize {
    if library_window(host, Some(window_id), cx).is_none() {
        return files.len();
    }
    let mut failed = 0;
    for file in files {
        let path = bay_platform::files::local_path(&file);
        let Some((kept, width, height)) = retain_image(&path) else {
            failed += 1;
            continue;
        };
        let media = LibraryMedia {
            id: new_id(host, "media", cx),
            name: Some(file_name_of(&path))
                .filter(|n| !n.is_empty())
                .unwrap_or("Image")
                .to_owned(),
            path: kept,
            width: f64::from(width).into(),
            height: f64::from(height).into(),
            created_at: now(host, cx).into(),
            source: None,
        };
        if !change(cx, |d| {
            d.add_media(media);
            true
        }) {
            failed += 1;
        }
    }
    failed
}

/// Opens a media file in its app (openMediaFile); a toast says when it can't.
pub(crate) fn open_media_file(path: &str, window_id: &str, cx: &mut App) {
    bay_platform::files::open_with_feedback(path, window_id, "Couldn’t open image", cx);
}

/// A media card's menu (mediaMenu); what goes wrong is said in a toast.
pub(crate) fn media_menu(host: &Host, window_id: &str, id: &str, cx: &mut App) {
    if library_window(host, Some(window_id), cx).is_none() {
        return;
    }
    let Some(media) = state(cx).and_then(|s| s.data.media.get(id)).cloned() else {
        return;
    };
    run_media_menu(host, window_id, &media, cx);
}

fn run_media_menu(host: &Host, window_id: &str, media: &LibraryMedia, cx: &mut App) {
    let exists = Path::new(&media.path).exists();
    let healthy = state(cx).is_some_and(|s| s.error.is_none());
    let items = [
        MenuItem::action("copy", "Copy Image").enabled(exists),
        MenuItem::action("save", "Save to Downloads").enabled(exists),
        MenuItem::action("share", "Share…")
            .enabled(exists && bay_platform::capabilities::CURRENT.share_sheet),
        MenuItem::action("source", "Open Source").enabled(media.source.is_some()),
        MenuItem::action("easel", "Add to Easel…").enabled(exists && healthy),
        MenuItem::separator(),
        MenuItem::action("remove", "Remove from Library").enabled(healthy),
    ];
    let media_id = media.id.clone();
    crate::window_menu(
        host,
        window_id,
        items.into(),
        cx,
        move |host, window_id, choice, cx| {
            let Some(media) = state(cx).and_then(|s| s.data.media.get(&media_id)).cloned() else {
                return;
            };
            let media = &media;
            let result = (|| -> Result<(), String> {
                match choice {
                    Some("copy") => {
                        let window = window_id.to_owned();
                        bay_platform::answer(
                            cx,
                            |done| host.copy_image(&media.path, done),
                            move |ok, cx| {
                                if !ok {
                                    crate::show(
                                        cx,
                                        &window,
                                        bay_host::Toast::plain("Couldn’t copy image")
                                            .message("The image is unavailable."),
                                    );
                                }
                            },
                        );
                    }
                    Some("save") => {
                        save_to_downloads(media)?;
                        crate::show(
                            cx,
                            window_id,
                            bay_host::Toast::plain("Saved to Downloads")
                                .message(media.name.clone()),
                        );
                    }
                    Some("share") => {
                        bay_parts::share::share_file(&media.path, &media.name, None, window_id);
                    }
                    Some("source") => {
                        if let Some(source) = &media.source {
                            bay_parts::page::open_from_page(
                                &host.pages(),
                                window_id,
                                &source.url,
                                bay_runtime::open::OpenMode::Foreground,
                                cx,
                            );
                        }
                    }
                    Some("easel") => choose_easel(host, window_id, &media.id, cx),
                    Some("remove") => {
                        let id = media.id.clone();
                        change(cx, |d| d.remove_media(&id));
                    }
                    _ => {}
                }
                Ok(())
            })();
            if let Err(message) = result {
                crate::show(
                    cx,
                    window_id,
                    bay_host::Toast::plain("Couldn’t complete media action").message(message),
                );
            }
        },
    );
}

/// Add to Easel…: a new Easel or one of them, the image put on it and the Easel opened (chooseEasel).
pub(crate) fn choose_easel(host: &Host, window_id: &str, media_id: &str, cx: &mut App) {
    choose_easel_then(host, window_id, media_id, cx, |_, _| {});
}

pub fn choose_easel_then(
    host: &Host,
    window_id: &str,
    media_id: &str,
    cx: &mut App,
    done: impl FnOnce(bool, &mut App) + 'static,
) {
    let mut docs: Vec<(String, String, f64)> = state(cx)
        .map(|s| {
            s.data
                .easels
                .values()
                .map(|e| (e.id.clone(), e.title.clone(), e.updated_at.0))
                .collect()
        })
        .unwrap_or_default();
    docs.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut items = vec![MenuItem::action("new", "New Easel…")];
    if !docs.is_empty() {
        items.push(MenuItem::separator());
    }
    items.extend(docs.iter().map(|(id, title, _)| {
        MenuItem::action(
            format!("easel:{id}"),
            if title.is_empty() {
                "Untitled Easel"
            } else {
                title
            },
        )
    }));
    let media_id = media_id.to_owned();
    crate::window_menu_result(
        host,
        window_id,
        items,
        cx,
        move |host, window_id, choice, cx| {
            let media_id = media_id.as_str();
            if !state(cx).is_some_and(|s| s.data.media.contains_key(media_id)) {
                return done(false, cx);
            };
            let easel = match choice {
                Some("new") => {
                    let options = PromptOptions::new("New Easel", "Create Easel")
                        .message("Give your Easel a name.")
                        .value("Untitled Easel")
                        .within(window_id);
                    let (host, window, media) =
                        (host.clone(), window_id.to_owned(), media_id.to_owned());
                    return bay_host::host(cx).prompt_result(
                        options,
                        cx,
                        Box::new(move |title, cx| {
                            let Some(title) = title else {
                                return done(false, cx);
                            };
                            let title = if title.is_empty() {
                                "Untitled Easel"
                            } else {
                                &title
                            };
                            let placed = create_easel_in(&host, &window, title, cx)
                                .is_some_and(|id| place_in_easel(&host, &window, &id, &media, cx));
                            done(placed, cx);
                        }),
                    );
                }
                Some(choice) => match choice.strip_prefix("easel:") {
                    Some(id) => id.to_owned(),
                    None => return done(false, cx),
                },
                None => return done(false, cx),
            };
            let placed = place_in_easel(host, window_id, &easel, media_id, cx);
            done(placed, cx);
        },
    );
}

/// A new Easel of the window's space, by its id.
fn create_easel_in(host: &Host, window_id: &str, title: &str, cx: &mut App) -> Option<String> {
    let w = library_window(host, Some(window_id), cx)?;
    let space = host.store(cx).windows.get(&w)?.space_id.clone();
    let (id, at) = (new_id(host, "easel", cx), now(host, cx));
    change(cx, |d| {
        d.create_easel(id.clone(), &space, title, at);
        true
    })
    .then_some(id)
}

fn place_in_easel(host: &Host, window_id: &str, easel: &str, media_id: &str, cx: &mut App) -> bool {
    let (item, at) = (new_id(host, "item", cx), now(host, cx));
    if change(cx, |d| d.add_media_to_easel(easel, media_id, item, at)) {
        open_easel(host, window_id, easel, cx);
        true
    } else {
        false
    }
}

/// A tab's menu in the Library (libraryTabMenu): open it, move it to another space, or close it.
pub(crate) fn tab_menu(host: &Host, window_id: &str, tab_id: &str, cx: &mut App) {
    let (spaces, current) = {
        let b = host.store(cx);
        let Some(tab) = b.tabs.get(tab_id) else {
            return;
        };
        let spaces: Vec<(String, String)> = bay_runtime::library::lists::public_space_ids(b)
            .into_iter()
            .filter_map(|id| b.spaces.get(&id).map(|s| (id, s.name.clone())))
            .collect();
        (spaces, tab.space_id.clone())
    };
    let items = [
        MenuItem::action("open", "Open Tab"),
        MenuItem::submenu(
            "Move to Space",
            spaces
                .iter()
                .map(|(id, name)| {
                    MenuItem::action(format!("space:{id}"), name.clone())
                        .checked(*id == current)
                        .enabled(*id != current)
                })
                .collect(),
        ),
        MenuItem::separator(),
        MenuItem::action("close", "Close Tab"),
    ];
    let tab = tab_id.to_owned();
    crate::window_menu(
        host,
        window_id,
        items.into(),
        cx,
        move |host, window_id, choice, cx| {
            if !host.store(cx).tabs.contains_key(&tab) {
                return;
            };
            let w = window_id.to_owned();
            match choice {
                Some("open") => {
                    host.edit(cx, |b| bay_runtime::library::actions::show_tab(b, &w, &tab))
                }
                Some("close") => host.close_tab(&tab, cx),
                Some(other) => {
                    if let Some(space) = other.strip_prefix("space:").map(str::to_owned) {
                        host.move_tab_to_space(&tab, &space, &w, cx);
                    }
                }
                None => {}
            }
        },
    );
}

/// A Boost's menu in the Library (libraryBoostMenu): edit it on its site or delete it.
pub(crate) fn boost_menu(
    host: &Host,
    window_id: &str,
    id: &str,
    site: &str,
    name: &str,
    cx: &mut App,
) {
    let items = [
        MenuItem::action("edit", "Edit on Site").symbol("paintbrush.pointed"),
        MenuItem::action("export", "Export Boost…").symbol("square.and.arrow.up"),
        MenuItem::separator(),
        MenuItem::action("delete", "Delete Boost…").symbol("trash"),
    ];
    let (id, site, name) = (id.to_owned(), site.to_owned(), name.to_owned());
    crate::window_menu(
        host,
        window_id,
        items.into(),
        cx,
        move |host, window_id, choice, cx| {
            let (id, site, name) = (id.as_str(), site.as_str(), name.as_str());
            if !state(cx)
                .is_some_and(|s| s.boosts.rows().iter().any(|b| b.id == id && b.host == site))
            {
                return;
            };
            match choice {
                Some("edit") => edit_boost_on_site(host, window_id, site, Some(id), cx),
                Some("export") => crate::boosts::export(id, window_id, cx),
                Some("delete") => {
                    let options = ConfirmOptions::new(
                    &format!("Delete “{name}”?"),
                    &format!(
                        "{site} goes back to how it looks without it, on your other devices too."
                    ),
                    "Delete",
                )
                .destructive()
                .within(window_id);
                    let id = id.to_owned();
                    bay_host::host(cx).when_confirmed(
                        options,
                        cx,
                        Box::new(move |cx| {
                            change_boosts(cx, |d| d.delete(&id));
                        }),
                    );
                }
                _ => {}
            }
        },
    );
}

/// A Boost's site in a new tab, with its editor (editBoostOnSite).
pub(crate) fn edit_boost_on_site(
    host: &Host,
    window_id: &str,
    site: &str,
    id: Option<&str>,
    cx: &mut App,
) {
    if library_window(host, Some(window_id), cx).is_none() {
        return;
    }
    let url = format!("https://{site}/");
    bay_parts::page::open_from_page(
        &host.pages(),
        window_id,
        &url,
        bay_runtime::open::OpenMode::Foreground,
        cx,
    );
    crate::boosts::open(host, window_id, id, false, cx);
}

/// Export Pinned Tabs: the same snapshots as sidebarExport.ts, saved through the native file panel.
pub fn export_pinned(host: &Host, window: &str, space: &str, choice: &str, cx: &mut App) {
    use bay_runtime::sidebar_export::{bookmarks_html, bookmarks_json, exported_space};
    let (name, text, ext) = {
        let b = host.store(cx);
        let ids = if choice == "export:all" {
            bay_runtime::library::lists::public_space_ids(b)
        } else {
            vec![space.to_owned()]
        };
        let spaces: Vec<_> = ids.iter().map(|id| exported_space(b, id)).collect();
        let name = if choice == "export:all" {
            "Bay pinned tabs".to_owned()
        } else {
            format!(
                "{} pinned tabs",
                b.spaces.get(space).map_or("Space", |s| s.name.as_str())
            )
        };
        let json = choice == "export:json";
        (
            name,
            if json {
                bookmarks_json(&spaces)
            } else {
                bookmarks_html(&spaces)
            },
            if json { "json" } else { "html" },
        )
    };
    let answer = bay_platform::services::answer(
        "sharing.saveText",
        serde_json::json!({"name":format!("{}.{}", name.replace(['/', ':'], "-"), ext), "text":text}),
    );
    let window = window.to_owned();
    cx.spawn(async move |cx| {
        let done = answer.await;
        if done.is_null() {
            return;
        }
        cx.update(|cx| {
            crate::show(
                cx,
                &window,
                bay_host::Toast::plain(if done == true {
                    "Pinned tabs exported"
                } else {
                    "Couldn’t export pinned tabs"
                }),
            )
        });
    })
    .detach();
}
