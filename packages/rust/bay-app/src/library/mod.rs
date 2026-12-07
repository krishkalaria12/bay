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
use bay_runtime::library::doc::{LibraryMedia, file_name_of};
use bay_runtime::library::lists::{fits_sidebar, public_window};
use bay_runtime::library::{LibraryData, Section, section_of};
use bay_state::{Browser, DataDir};
use bay_widgets::MenuItem;
use gpui::{App, Entity, Global};

use crate::app::{Shell, update_store};
use crate::prompts::{ConfirmOptions, PromptOptions, prompt, when_confirmed};

pub use button::library_button;
pub use page::LibraryPage;
pub use sidebar::{LibrarySidebar, shown as shown_sidebar, sidebar_section};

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
    crate::app::data_dir()
}

/// Reads the documents the first time the Library shows (startLibrary).
pub fn start(cx: &mut App) {
    if cx.try_global::<LibraryState>().is_some_and(|s| s.loaded) {
        return;
    }
    let dir = data_dir();
    let (data, error) = match dir.as_ref().map(LibraryData::load) {
        Some(Err(e)) => (
            LibraryData::default(),
            Some(format!("Couldn't read Library: {e}")),
        ),
        Some(Ok(data)) => (data, None),
        None => (LibraryData::default(), None),
    };
    let (boosts, boosts_error) = match dir.as_ref().map(BoostsDoc::load) {
        Some(Err(e)) => (
            BoostsDoc::default(),
            Some(format!("Couldn't read Boosts: {e}")),
        ),
        Some(Ok(doc)) => (doc, None),
        None => (BoostsDoc::default(), None),
    };
    let state = cx.default_global::<LibraryState>();
    state.loaded = true;
    state.data = data;
    state.error = error;
    state.boosts = boosts;
    state.boosts_error = boosts_error;
    crate::platform::boosts::set_boosts(&bay_runtime::boosts::engine_boosts(&state.boosts.0));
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
        eprintln!("bay: library.json couldn't be written: {e}");
    }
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
        eprintln!("bay: boosts.json couldn't be written: {e}");
    }
    crate::platform::boosts::set_boosts(&bay_runtime::boosts::engine_boosts(&state.boosts.0));
    cx.refresh_windows();
}

/// The window a Library command acts in: the one given, else the frontmost; never a private one, which says so
/// (libraryWindow).
fn library_window(shell: &Entity<Shell>, window_id: Option<&str>, cx: &mut App) -> Option<String> {
    let b = &shell.read(cx).store;
    let window = b.resolve_window_id(window_id)?;
    if public_window(b, &window) {
        return Some(window);
    }
    private_toast(&window, cx);
    None
}

/// A private window's Library command (libraryWindow): the Library is saved on this Mac.
fn private_toast(window_id: &str, cx: &mut App) {
    crate::toast::show(
        cx,
        window_id,
        crate::toast::Toast::new("books.vertical", "Open Library in a Regular Window")
            .message("Library and Easels are saved on this Mac."),
    );
}

/// Shows the Library (openLibrary): in the sidebar where it fits, else as a page.
pub fn open_library(
    shell: &Entity<Shell>,
    window_id: Option<&str>,
    section: Option<&str>,
    cx: &mut App,
) {
    shell.update(cx, |shell, cx| {
        if let Some(w) = shell.store.resolve_window_id(window_id) {
            open_library_in(&mut shell.store, &w, section, cx);
        }
        shell.changed(cx);
    });
}

/// openLibrary on the store itself, for the commands that run inside the shell's update.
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
    shell: &Entity<Shell>,
    window_id: Option<&str>,
    section: Option<&str>,
    cx: &mut App,
) {
    let Some(w) = library_window(shell, window_id, cx) else {
        return;
    };
    sidebar::close(&w, cx);
    start(cx);
    let section = section.map(str::to_owned);
    update_store(shell, cx, |b| {
        bay_runtime::library::actions::open_library_page(b, &w, section.as_deref())
    });
}

/// The Library button: shows the Library, or puts it away when the sidebar shows it (toggleLibrary).
pub fn toggle_library(shell: &Entity<Shell>, window_id: &str, cx: &mut App) {
    if sidebar_section(window_id, cx).is_some() {
        sidebar::close(window_id, cx);
    } else {
        open_library(shell, Some(window_id), None, cx);
    }
}

/// Opens an Easel in its pinned tab (openEasel).
pub fn open_easel(shell: &Entity<Shell>, window_id: &str, id: &str, cx: &mut App) {
    let Some(w) = library_window(shell, Some(window_id), cx) else {
        return;
    };
    let Some(title) = state(cx)
        .and_then(|s| s.data.easels.get(id))
        .map(|e| e.title.clone())
    else {
        return;
    };
    let id = id.to_owned();
    update_store(shell, cx, |b| {
        bay_runtime::library::actions::open_easel_tab(b, &w, &id, &title);
    });
}

fn new_id(shell: &Entity<Shell>, prefix: &str, cx: &App) -> String {
    shell.read(cx).store.new_id(prefix)
}

fn now(shell: &Entity<Shell>, cx: &App) -> f64 {
    shell.read(cx).store.now()
}

/// A new Easel in the window's space, opened (newEasel).
pub fn new_easel(
    shell: &Entity<Shell>,
    window_id: &str,
    title: &str,
    cx: &mut App,
) -> Option<String> {
    let w = library_window(shell, Some(window_id), cx)?;
    let space = shell.read(cx).store.windows.get(&w)?.space_id.clone();
    let (id, at) = (new_id(shell, "easel", cx), now(shell, cx));
    let made = change(cx, |d| {
        d.create_easel(id.clone(), &space, title, at);
        true
    });
    if made {
        open_easel(shell, &w, &id, cx);
    }
    made.then_some(id)
}

/// An Easel's menu (easelMenu).
pub fn easel_menu(shell: &Entity<Shell>, window_id: &str, id: &str, cx: &mut App) {
    let items = [
        MenuItem::action("open", "Open Easel"),
        MenuItem::action("rename", "Rename…"),
        MenuItem::action("duplicate", "Duplicate"),
        MenuItem::separator(),
        MenuItem::action("delete", "Delete Easel…"),
    ];
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let weak = shell.downgrade();
    let (window_id, id) = (window_id.to_owned(), id.to_owned());
    origin.show(items.into(), cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        let shell = &shell;
        let window_id = window_id.as_str();
        let id = id.as_str();
        if !shell.read(cx).store.windows.contains_key(window_id) {
            return;
        };
        if !state(cx).is_some_and(|s| s.data.easels.contains_key(id)) {
            return;
        };
        match choice.as_deref() {
            Some("open") => open_easel(shell, window_id, id, cx),
            Some("rename") => {
                let Some(title) = state(cx)
                    .and_then(|s| s.data.easels.get(id))
                    .map(|e| e.title.clone())
                else {
                    return;
                };
                rename_easel(shell, window_id, id, &title, cx);
            }
            Some("duplicate") => {
                let (copy_id, at) = (new_id(shell, "easel", cx), now(shell, cx));
                let ids: Vec<String> = state(cx)
                    .and_then(|s| s.data.easels.get(id))
                    .map(|e| e.items.iter().map(|_| new_id(shell, "item", cx)).collect())
                    .unwrap_or_default();
                let mut ids = ids.into_iter();
                let copied = change(cx, |d| {
                    d.duplicate_easel(id, copy_id.clone(), || ids.next().unwrap_or_default(), at)
                        .is_some()
                });
                if copied {
                    open_easel(shell, window_id, &copy_id, cx);
                }
            }
            Some("delete") => remove_easel(shell, window_id, id, cx),
            _ => {}
        }
    });
}

/// Asks for the Easel's new name (renameEasel).
pub(crate) fn rename_easel(
    shell: &Entity<Shell>,
    window_id: &str,
    id: &str,
    title: &str,
    cx: &mut App,
) {
    let options = PromptOptions::new("Rename Easel", "Rename")
        .value(title)
        .within(window_id);
    let (shell, id) = (shell.clone(), id.to_owned());
    prompt(options, cx, move |next, cx| {
        let at = now(&shell, cx);
        change(cx, |d| d.rename_easel(&id, &next, at));
    });
}

/// Deletes the Easel after asking, and closes its tabs (removeEasel).
pub(crate) fn remove_easel(shell: &Entity<Shell>, window_id: &str, id: &str, cx: &mut App) {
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
    let (shell, id, window) = (shell.clone(), id.to_owned(), window_id.to_owned());
    when_confirmed(options, cx, move |cx| {
        let deleting = id.clone();
        crate::sharing::easels::before_delete(&id, &window, cx, move |ok, cx| {
            if ok && change(cx, |d| d.delete_easel(&deleting)) {
                update_store(&shell, cx, |b| {
                    let tabs = bay_runtime::library::actions::easel_tabs(b, &deleting);
                    b.close_tabs(&tabs);
                });
            }
        });
    });
}

/// Where a copy saved to Downloads goes: `BAY_DOWNLOADS_DIR`, else ~/Downloads.
pub(crate) fn downloads_dir() -> Option<PathBuf> {
    std::env::var_os("BAY_DOWNLOADS_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join("Downloads")))
}

/// A name in the folder no file has yet: "Name.png", else "Name 2.png", …
pub(crate) fn free_path(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let stem: String = name
        .chars()
        .map(|c| if matches!(c, '/' | ':') { '-' } else { c })
        .collect();
    let stem = if stem.trim().is_empty() {
        "Image".to_owned()
    } else {
        stem
    };
    (1..)
        .map(|n| {
            if n == 1 {
                dir.join(format!("{stem}.{ext}"))
            } else {
                dir.join(format!("{stem} {n}.{ext}"))
            }
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{stem}.{ext}")))
}

/// A copy of the image in Downloads (saveCaptureImage).
fn save_to_downloads(media: &LibraryMedia) -> Result<(), String> {
    let dir = downloads_dir().ok_or("The image couldn't be saved to Downloads.")?;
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
        .map_err(|_| "The image couldn't be saved to Downloads.".into())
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

/// Import Images…: the chosen files kept in the Library; how many couldn't be (importMediaFiles).
pub fn import_media(
    shell: &Entity<Shell>,
    window_id: &str,
    cx: &mut App,
    done: impl FnOnce(usize, &mut App) + 'static,
) {
    if library_window(shell, Some(window_id), cx).is_none() {
        return done(0, cx);
    }
    let parent = crate::platform::services::ServiceParent::capture(cx, Some(window_id));
    let (shell, window_id) = (shell.clone(), window_id.to_owned());
    crate::platform::answer(
        cx,
        |done| crate::platform::files::choose_files(parent, done),
        move |files, cx| {
            let failed = import_media_files(&shell, &window_id, files, cx);
            done(failed, cx);
        },
    );
}

/// The chosen files kept in the Library; how many couldn't be.
fn import_media_files(
    shell: &Entity<Shell>,
    window_id: &str,
    files: Vec<String>,
    cx: &mut App,
) -> usize {
    if library_window(shell, Some(window_id), cx).is_none() {
        return files.len();
    }
    let mut failed = 0;
    for file in files {
        let path = file.strip_prefix("file://").map_or_else(
            || file.clone(),
            |p| bay_core::js::decode_uri_component(p).unwrap_or_else(|| p.to_owned()),
        );
        let Some((kept, width, height)) = retain_image(&path) else {
            failed += 1;
            continue;
        };
        let media = LibraryMedia {
            id: new_id(shell, "media", cx),
            name: Some(file_name_of(&path))
                .filter(|n| !n.is_empty())
                .unwrap_or("Image")
                .to_owned(),
            path: kept,
            width: f64::from(width).into(),
            height: f64::from(height).into(),
            created_at: now(shell, cx).into(),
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
pub fn open_media_file(path: &str, window_id: &str, cx: &mut App) {
    crate::platform::files::open_with_feedback(path, window_id, "Couldn't Open Image", cx);
}

/// A media card's menu (mediaMenu); what goes wrong is said in a toast.
pub fn media_menu(shell: &Entity<Shell>, window_id: &str, id: &str, cx: &mut App) {
    if library_window(shell, Some(window_id), cx).is_none() {
        return;
    }
    let Some(media) = state(cx).and_then(|s| s.data.media.get(id)).cloned() else {
        return;
    };
    run_media_menu(shell, window_id, &media, cx);
}

fn run_media_menu(shell: &Entity<Shell>, window_id: &str, media: &LibraryMedia, cx: &mut App) {
    let exists = Path::new(&media.path).exists();
    let healthy = state(cx).is_some_and(|s| s.error.is_none());
    let items = [
        MenuItem::action("copy", "Copy Image").enabled(exists),
        MenuItem::action("save", "Save to Downloads").enabled(exists),
        MenuItem::action("share", "Share…")
            .enabled(exists && crate::platform::capabilities::CURRENT.share_sheet),
        MenuItem::action("source", "Open Source").enabled(media.source.is_some()),
        MenuItem::action("easel", "Add to Easel…").enabled(exists && healthy),
        MenuItem::separator(),
        MenuItem::action("remove", "Remove from Library").enabled(healthy),
    ];
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let (weak, window_id, media_id) = (shell.downgrade(), window_id.to_owned(), media.id.clone());
    origin.show(items.into(), cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !shell.read(cx).store.windows.contains_key(&window_id) {
            return;
        };
        let Some(media) = state(cx).and_then(|s| s.data.media.get(&media_id)).cloned() else {
            return;
        };
        let (shell, window_id, media) = (&shell, window_id.as_str(), &media);
        let result = (|| -> Result<(), String> {
            match choice.as_deref() {
                Some("copy") => {
                    let window = window_id.to_owned();
                    crate::platform::answer(
                        cx,
                        |done| crate::capture::copy_to_clipboard(&media.path, None, done),
                        move |ok, cx| {
                            if !ok {
                                crate::toast::show(
                                    cx,
                                    &window,
                                    crate::toast::Toast::plain("Couldn't Copy Image")
                                        .message("The image is unavailable."),
                                );
                            }
                        },
                    );
                }
                Some("save") => {
                    save_to_downloads(media)?;
                    crate::toast::show(
                        cx,
                        window_id,
                        crate::toast::Toast::plain("Saved to Downloads")
                            .message(media.name.clone()),
                    );
                }
                Some("share") => {
                    crate::sharing::sheet::share_file(&media.path, &media.name, None, window_id);
                }
                Some("source") => {
                    if let Some(source) = &media.source {
                        crate::pages::open_from_page(
                            shell,
                            window_id,
                            &source.url,
                            bay_runtime::open::OpenMode::Foreground,
                            cx,
                        );
                    }
                }
                Some("easel") => choose_easel(shell, window_id, &media.id, cx),
                Some("remove") => {
                    let id = media.id.clone();
                    change(cx, |d| d.remove_media(&id));
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(message) = result {
            crate::toast::show(
                cx,
                window_id,
                crate::toast::Toast::plain("Couldn't Complete Media Action").message(message),
            );
        }
    });
}

/// Add to Easel…: a new Easel or one of them, the image put on it and the Easel opened (chooseEasel).
pub(crate) fn choose_easel(shell: &Entity<Shell>, window_id: &str, media_id: &str, cx: &mut App) {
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
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let weak = shell.downgrade();
    let (window_id, media_id) = (window_id.to_owned(), media_id.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        let shell = &shell;
        let window_id = window_id.as_str();
        let media_id = media_id.as_str();
        if !shell.read(cx).store.windows.contains_key(window_id) {
            return;
        };
        if !state(cx).is_some_and(|s| s.data.media.contains_key(media_id)) {
            return;
        };
        let easel = match choice.as_deref() {
            Some("new") => {
                let options = PromptOptions::new("New Easel", "Create Easel")
                    .message("Give your Easel a name.")
                    .value("Untitled Easel")
                    .within(window_id);
                let (shell, window, media) =
                    (shell.clone(), window_id.to_owned(), media_id.to_owned());
                return prompt(options, cx, move |title, cx| {
                    let title = if title.is_empty() {
                        "Untitled Easel"
                    } else {
                        &title
                    };
                    if let Some(id) = create_easel_in(&shell, &window, title, cx) {
                        place_in_easel(&shell, &window, &id, &media, cx);
                    }
                });
            }
            Some(choice) => match choice.strip_prefix("easel:") {
                Some(id) => id.to_owned(),
                None => return,
            },
            None => return,
        };
        place_in_easel(shell, window_id, &easel, media_id, cx);
    });
}

/// A new Easel of the window's space, by its id.
fn create_easel_in(
    shell: &Entity<Shell>,
    window_id: &str,
    title: &str,
    cx: &mut App,
) -> Option<String> {
    let w = library_window(shell, Some(window_id), cx)?;
    let space = shell.read(cx).store.windows.get(&w)?.space_id.clone();
    let (id, at) = (new_id(shell, "easel", cx), now(shell, cx));
    change(cx, |d| {
        d.create_easel(id.clone(), &space, title, at);
        true
    })
    .then_some(id)
}

fn place_in_easel(
    shell: &Entity<Shell>,
    window_id: &str,
    easel: &str,
    media_id: &str,
    cx: &mut App,
) {
    let (item, at) = (new_id(shell, "item", cx), now(shell, cx));
    if change(cx, |d| d.add_media_to_easel(easel, media_id, item, at)) {
        open_easel(shell, window_id, easel, cx);
    }
}

/// A tab's menu in the Library (libraryTabMenu): open it, move it to another space, or close it.
pub fn tab_menu(shell: &Entity<Shell>, window_id: &str, tab_id: &str, cx: &mut App) {
    let (spaces, current) = {
        let b = &shell.read(cx).store;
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
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let weak = shell.downgrade();
    let (window_id, tab_id) = (window_id.to_owned(), tab_id.to_owned());
    origin.show(items.into(), cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        let shell = &shell;
        let window_id = window_id.as_str();
        let tab_id = tab_id.as_str();
        if !shell.read(cx).store.windows.contains_key(window_id) {
            return;
        };
        if !shell.read(cx).store.tabs.contains_key(tab_id) {
            return;
        };

        let (w, tab) = (window_id.to_owned(), tab_id.to_owned());
        match choice.as_deref() {
            Some("open") => update_store(shell, cx, |b| {
                bay_runtime::library::actions::show_tab(b, &w, &tab)
            }),
            Some("close") => shell.update(cx, |shell, cx| shell.close_tab(&tab, cx)),
            Some(other) => {
                if let Some(space) = other.strip_prefix("space:").map(str::to_owned) {
                    crate::prompts::move_tab_to_space(&tab, &space, &w, cx);
                }
            }
            None => {}
        }
    });
}

/// A Boost's menu in the Library (libraryBoostMenu): edit it on its site or delete it.
pub fn boost_menu(
    shell: &Entity<Shell>,
    window_id: &str,
    id: &str,
    host: &str,
    name: &str,
    cx: &mut App,
) {
    let items = [
        MenuItem::action("edit", "Edit on Site").symbol("paintbrush.pointed"),
        MenuItem::action("export", "Export Boost…").symbol("square.and.arrow.up"),
        MenuItem::separator(),
        MenuItem::action("delete", "Delete Boost…").symbol("trash"),
    ];
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let weak = shell.downgrade();
    let (window_id, id, host, name) = (
        window_id.to_owned(),
        id.to_owned(),
        host.to_owned(),
        name.to_owned(),
    );
    origin.show(items.into(), cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        let shell = &shell;
        let window_id = window_id.as_str();
        let id = id.as_str();
        let host = host.as_str();
        let name = name.as_str();
        if !shell.read(cx).store.windows.contains_key(window_id) {
            return;
        };
        if !state(cx).is_some_and(|s| s.boosts.rows().iter().any(|b| b.id == id && b.host == host))
        {
            return;
        };
        match choice.as_deref() {
            Some("edit") => edit_boost_on_site(shell, window_id, host, Some(id), cx),
            Some("export") => crate::boosts::export(id, window_id, cx),
            Some("delete") => {
                let options = ConfirmOptions::new(
                    &format!("Delete “{name}”?"),
                    &format!(
                        "{host} goes back to how it looks without it, on your other computers too."
                    ),
                    "Delete",
                )
                .destructive()
                .within(window_id);
                let id = id.to_owned();
                when_confirmed(options, cx, move |cx| {
                    change_boosts(cx, |d| d.delete(&id));
                });
            }
            _ => {}
        }
    });
}

/// A Boost's site in a new tab, with its editor (editBoostOnSite).
pub fn edit_boost_on_site(
    shell: &Entity<Shell>,
    window_id: &str,
    host: &str,
    id: Option<&str>,
    cx: &mut App,
) {
    if library_window(shell, Some(window_id), cx).is_none() {
        return;
    }
    let url = format!("https://{host}/");
    crate::pages::open_from_page(
        shell,
        window_id,
        &url,
        bay_runtime::open::OpenMode::Foreground,
        cx,
    );
    crate::boosts::open(shell, window_id, id, false, cx);
}

/// Export Pinned Tabs: the same snapshots as sidebarExport.ts, saved through the native file panel.
pub fn export_pinned(shell: &Entity<Shell>, window: &str, space: &str, choice: &str, cx: &mut App) {
    use bay_runtime::sidebar_export::{bookmarks_html, bookmarks_json, exported_space};
    let (name, text, ext) = {
        let b = &shell.read(cx).store;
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
    let answer = crate::platform::services::answer(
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
            crate::toast::show(
                cx,
                &window,
                crate::toast::Toast::plain(if done == true {
                    "Pinned Tabs Exported"
                } else {
                    "Couldn't Export Pinned Tabs"
                }),
            )
        });
    })
    .detach();
}
