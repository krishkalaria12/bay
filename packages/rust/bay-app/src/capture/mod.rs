//! Capture, as Arc's (components/capture: state.ts, service.ts, captureEngine.ts): ⇧⌘2 puts a selection into the page
//! (bay-runtime capture::script); the picture the engine takes shows over the page with its actions (layer.rs), Mark
//! Up draws on it (markup.rs). Capture Full Page saves the whole page to Downloads at once; Capture in Portrait frames
//! the page on its space's colours, copied and kept in Downloads and the Library. Quote cards are in quote.rs.
//!
//! Each capture is a job of its tab's (bay-runtime capture::session): the engine's answers come back through the
//! shell's queue as a `Reply`, and one that comes back after the capture moved on does nothing.

mod layer;
mod markup;
mod probe;
mod quote;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::platform::capture as engine;
use bay_runtime::capture::portrait::{PORTRAIT_SCALE, portrait_colors};
use bay_runtime::capture::script::capture_script;
use bay_runtime::capture::session::{
    Begin, CaptureArea, CapturedImage, Captures, Installed, Message, PageChange, Session, Shot,
    Taken,
};
use bay_runtime::capture::{CaptureKind, capture_name};
use bay_runtime::library::doc::{CaptureSource, LibraryMedia, file_name_of, web_link};
use gpui::{App, Entity, Global};
use serde_json::Value;

use crate::app::{Inbound, Shell};
use crate::sharing::sheet;
pub(crate) use crate::toast;

pub use layer::layer;
pub use quote::share_selection_quote;

const ICON: &str = "camera.viewfinder";

/// Every tab's capture and the views showing them.
#[derive(Default)]
pub struct CaptureState {
    pub captures: Captures,
    layers: HashMap<String, Entity<layer::CaptureLayer>>,
}

impl Global for CaptureState {}

/// An engine's answer for a capture, queued back to the shell.
pub enum Reply {
    /// The selection's script went in (`"true"`), or the page couldn't run it.
    Installed {
        tab_id: String,
        generation: u64,
        answer: Option<String>,
    },
    /// The picture of an area, or of what the page shows.
    Shot {
        tab_id: String,
        generation: u64,
        image: Option<Value>,
        area: Option<CaptureArea>,
    },
    /// The whole page's picture, for Downloads.
    FullPage {
        tab_id: String,
        image: Option<Value>,
    },
    /// The page at 2×, for Portrait's frame.
    Portrait {
        tab_id: String,
        image: Option<Value>,
    },
    /// The page as it's shown, a base64 PNG, for the developer's screenshot.
    Screenshot { tab_id: String, png: Option<String> },
    /// The selection and the text round it, for a quote card.
    Quote {
        tab_id: String,
        url: String,
        answer: Option<String>,
    },
}

fn state(cx: &mut App) -> &mut CaptureState {
    cx.default_global::<CaptureState>()
}

/// The tab's capture, if it has one.
pub fn session(tab_id: &str, cx: &App) -> Option<Session> {
    cx.try_global::<CaptureState>()
        .and_then(|s| s.captures.session(tab_id).cloned())
}

/// The commands of the menu bar's: Capture, Capture Full Page, Capture in Portrait, on the shown tab; and Developer
/// Mode's Copy Screenshot.
pub fn command(shell: &Shell, command: &str, tab_id: &str, cx: &mut App) {
    match command {
        "capture" => begin(shell, tab_id, None, cx),
        "captureFullPage" => full_page(shell, tab_id, cx),
        "capturePortrait" => portrait(shell, tab_id, cx),
        "copyScreenshot" => screenshot(shell, tab_id),
        _ => {}
    }
}

/// A tab that can be captured: a web page, not one of the app's own (which says so). Its address.
fn capturable(shell: &Shell, tab_id: &str, cx: &mut App) -> Option<String> {
    let tab = shell.store.tabs.get(tab_id)?;
    if tab.url.is_empty() || shell.live(tab_id).is_none() {
        return None;
    }
    if bay_state::model::internal_page_of(tab.destination()).is_some() {
        let window = tab.window_id.clone();
        toast::show(
            cx,
            &window,
            toast::Toast::new(ICON, "Can’t Capture This Page")
                .message("Capture works on web pages."),
        );
        return None;
    }
    Some(tab.url.clone())
}

/// Capture on a tab's page: the selection, or with one up, takes it away (⇧⌘2 again). `start` begins with a drag
/// from there (⌘⇧ and a drag on the page).
pub fn begin(shell: &Shell, tab_id: &str, start: Option<(f64, f64)>, cx: &mut App) {
    match state(cx).captures.begin(tab_id, start.is_some()) {
        Begin::Cancel => return cancel(shell, tab_id, cx),
        Begin::Busy => return,
        Begin::Start => {}
    }
    let Some(url) = capturable(shell, tab_id, cx) else {
        return;
    };
    let generation = state(cx).captures.start_selecting(tab_id, &url);
    let (queue, tab) = (shell.queue(), tab_id.to_owned());
    shell.evaluate_in(tab_id, &capture_script(true, start), move |answer| {
        let _ = queue.unbounded_send(Inbound::Capture(Reply::Installed {
            tab_id: tab,
            generation,
            answer,
        }));
    });
    cx.refresh_windows();
}

/// Takes the capture away, and the selection out of the page with it.
pub fn cancel(shell: &Shell, tab_id: &str, cx: &mut App) {
    if state(cx).captures.cancel(tab_id) {
        shell.evaluate_in(tab_id, &capture_script(false, None), |_| {});
    }
    state(cx).layers.remove(tab_id);
    cx.refresh_windows();
}

/// Puts the capture away, the page taking the keyboard back.
pub fn close(shell: &Shell, tab_id: &str, cx: &mut App) {
    if state(cx).captures.session(tab_id).is_none() {
        return;
    }
    cancel(shell, tab_id, cx);
    shell.tab_command(tab_id, "focus");
}

/// Takes the picture again.
pub fn retake(shell: &Shell, tab_id: &str, cx: &mut App) {
    state(cx).captures.cancel(tab_id);
    state(cx).layers.remove(tab_id);
    begin(shell, tab_id, None, cx);
}

/// Esc in the page (closeCaptureOnEscape): a taken capture is put away. Whether it was.
pub fn escape(shell: &Shell, tab_id: &str, cx: &mut App) -> bool {
    if !state(cx).captures.closes_on_escape(tab_id) {
        return false;
    }
    close(shell, tab_id, cx);
    true
}

/// The page's pixels per CSS px: the screen's scale times the tab's zoom.
fn pixel_ratio(shell: &Shell, tab_id: &str) -> f64 {
    let scale = shell
        .live(tab_id)
        .map_or(2., |l| engine::backing_scale(l.page()));
    let zoom = shell.store.tabs.get(tab_id).map_or(1., |t| t.zoom.0);
    scale * if zoom > 0. { zoom } else { 1. }
}

fn shoot(shell: &Shell, tab_id: &str, generation: u64, shot: Shot, area: Option<CaptureArea>) {
    let Some(live) = shell.live(tab_id) else {
        return;
    };
    let (queue, tab) = (shell.queue(), tab_id.to_owned());
    engine::page_image(
        live.page(),
        &shot.options(pixel_ratio(shell, tab_id)),
        move |image| {
            let _ = queue.unbounded_send(Inbound::Capture(Reply::Shot {
                tab_id: tab,
                generation,
                image,
                area,
            }));
        },
    );
}

/// The tab's title as a capture's name takes it: its own name, else its page's.
fn title_of(shell: &Shell, tab_id: &str) -> (String, String) {
    shell
        .store
        .tabs
        .get(tab_id)
        .map_or_else(Default::default, |t| {
            (
                t.custom_title
                    .clone()
                    .filter(|c| !c.is_empty())
                    .unwrap_or_else(|| t.title.clone()),
                t.url.clone(),
            )
        })
}

fn name_for(shell: &Shell, tab_id: &str, kind: CaptureKind) -> String {
    let (title, url) = title_of(shell, tab_id);
    capture_name(&title, &url, bay_runtime::capture::local_now(), kind)
}

fn window_of(shell: &Shell, tab_id: &str) -> Option<String> {
    shell.store.tabs.get(tab_id).map(|t| t.window_id.clone())
}

fn failed_to_paint(cx: &mut App, window: &str) {
    toast::show(
        cx,
        window,
        toast::Toast::new(ICON, "Couldn’t Capture the Page")
            .message("The page didn’t paint in time."),
    );
}

/// What the selection in a page sends (pageMessage "capture"), and ⌘⇧ pressed on the page ("captureGesture").
pub fn page_message(shell: &Shell, tab_id: &str, payload: &Value, cx: &mut App) {
    let data = payload.get("data").unwrap_or(&Value::Null);
    match payload.get("kind").and_then(Value::as_str) {
        Some("capture") => match state(cx).captures.message(tab_id, data) {
            Message::Ignored => {}
            Message::Cancelled | Message::Dropped => {
                state(cx).layers.remove(tab_id);
                cx.refresh_windows();
            }
            Message::FullPage { portrait: true } => portrait(shell, tab_id, cx),
            Message::FullPage { portrait: false } => full_page(shell, tab_id, cx),
            Message::Shoot {
                generation,
                shot,
                area,
            } => {
                shoot(shell, tab_id, generation, shot, Some(area));
                cx.refresh_windows();
            }
        },
        Some("captureGesture") => {
            let at = |k: &str| {
                data.get(k)
                    .and_then(Value::as_f64)
                    .filter(|n| n.is_finite())
            };
            if let (Some(x), Some(y)) = (at("x"), at("y"))
                && state(cx).captures.begin(tab_id, true) != Begin::Busy
            {
                begin(shell, tab_id, Some((x, y)), cx);
            }
        }
        _ => {}
    }
}

/// An engine's answer for a capture.
pub fn reply(shell: &Shell, reply: Reply, cx: &mut App) {
    match reply {
        Reply::Installed {
            tab_id,
            generation,
            answer,
        } => {
            let installed = answer.as_deref() == Some("true");
            match state(cx).captures.installed(&tab_id, generation, installed) {
                Installed::Stale => {}
                Installed::Focus => shell.tab_command(&tab_id, "focus"),
                Installed::Viewport => shoot(shell, &tab_id, generation, Shot::default(), None),
            }
        }
        Reply::Shot {
            tab_id,
            generation,
            image,
            area,
        } => {
            let image = image.as_ref().and_then(CapturedImage::from_json);
            let name = name_for(shell, &tab_id, CaptureKind::Area);
            let taken = state(cx)
                .captures
                .shot(&tab_id, generation, image, area, name);
            if taken == Taken::Failed
                && let Some(window) = window_of(shell, &tab_id)
            {
                failed_to_paint(cx, &window);
            }
            cx.refresh_windows();
        }
        Reply::FullPage { tab_id, image } => {
            let Some(window) = window_of(shell, &tab_id) else {
                return;
            };
            let Some(image) = image.as_ref().and_then(CapturedImage::from_json) else {
                return failed_to_paint(cx, &window);
            };
            let saved = save_to_downloads(
                &image.path,
                &name_for(shell, &tab_id, CaptureKind::FullPage),
            );
            saved_toast(cx, &window, saved, "Saved Full Page Capture");
        }
        Reply::Portrait { tab_id, image } => framed(shell, &tab_id, image, cx),
        Reply::Screenshot { tab_id, png } => screenshot_taken(shell, &tab_id, png, cx),
        Reply::Quote {
            tab_id,
            url,
            answer,
        } => {
            let copied = quote::selection_read(shell, &tab_id, &url, answer.as_deref(), cx);
            crate::site::quoted(&tab_id, copied, cx);
        }
    }
}

/// A capture is put away when its page goes: its tab closed, or another document loaded in it.
pub fn follow(shell: &Shell, cx: &mut App) {
    let Some(tabs) = cx.try_global::<CaptureState>().map(|s| s.captures.tabs()) else {
        return;
    };
    for tab_id in tabs {
        let url = shell.store.tabs.get(&tab_id).map(|t| t.url.as_str());
        match state(cx).captures.page_changed(&tab_id, url) {
            PageChange::Kept => {}
            PageChange::Closed => {
                state(cx).layers.remove(&tab_id);
                cx.refresh_windows();
            }
            PageChange::Left => cancel(shell, &tab_id, cx),
        }
    }
}

// MARK: The picture

/// Where copies saved to Downloads go: `BAY_DOWNLOADS_DIR`, else ~/Downloads.
fn downloads_dir() -> Option<PathBuf> {
    std::env::var_os("BAY_DOWNLOADS_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join("Downloads")))
}

/// A copy in Downloads named `name` (numbered when that's taken): its path (saveImage).
fn save_to_downloads(path: &str, name: &str) -> Option<String> {
    let target = crate::library::free_path(&downloads_dir()?, name, "png");
    std::fs::copy(path, &target).ok()?;
    Some(target.to_string_lossy().into_owned())
}

/// The picture on the clipboard. A check sets `BAY_DEV_CLIPBOARD` to a file, and the copy is noted there instead.
pub(crate) fn copy_to_clipboard(path: &str, link: Option<&str>, done: impl FnOnce(bool) + 'static) {
    if let Some(log) = std::env::var_os("BAY_DEV_CLIPBOARD") {
        use std::io::Write;
        let line = format!("{path}\t{}\n", link.unwrap_or_default());
        return done(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .and_then(|mut f| f.write_all(line.as_bytes()))
                .is_ok(),
        );
    }
    match link {
        Some(link) => engine::copy_quote(path, link, done),
        None => engine::copy_image(path, done),
    }
}

fn saved_toast(cx: &mut App, window: &str, saved: Option<String>, title: &str) {
    let Some(path) = saved else {
        return toast::show(
            cx,
            window,
            toast::Toast::new(ICON, "Couldn’t Save the Capture")
                .message("Bay couldn’t write to Downloads."),
        );
    };
    let file = file_name_of(&path).to_owned();
    toast::show(
        cx,
        window,
        toast::Toast::new("arrow.down.circle", title)
            .message(format!("In Downloads as {file}"))
            .reveal(path),
    );
}

/// Copy (⌘C, ↩): the picture on the clipboard, and the capture put away.
pub fn copy(shell: &Shell, tab_id: &str, cx: &mut App) {
    let (Some(session), Some(window)) = (
        state(cx).captures.ready(tab_id).cloned(),
        window_of(shell, tab_id),
    ) else {
        return;
    };
    close(shell, tab_id, cx);
    crate::platform::answer(
        cx,
        |done| match session.image.as_ref() {
            Some(i) => copy_to_clipboard(&i.path, None, done),
            None => done(false),
        },
        move |copied, cx| {
            let shown = if copied {
                toast::Toast::new("doc.on.doc", "Copied Capture")
            } else {
                toast::Toast::new(ICON, "Couldn’t Copy the Capture")
            };
            toast::show(cx, &window, shown);
        },
    );
}

/// Share: the share sheet for the picture, under its own name; the capture stays up.
pub fn share(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    let Some(session) = state(cx).captures.ready(tab_id).cloned() else {
        return;
    };
    let (Some(image), Some(window)) = (session.image, window_of(shell.read(cx), tab_id)) else {
        return;
    };
    sheet::share_file(&image.path, &session.name, None, &window);
}

/// Copy Screenshot (Developer Mode): the page as it's shown, on the clipboard.
fn screenshot(shell: &Shell, tab_id: &str) {
    let Some(live) = shell.live(tab_id) else {
        return;
    };
    let (queue, tab) = (shell.queue(), tab_id.to_owned());
    engine::page_screenshot(live.page(), move |png| {
        let _ = queue.unbounded_send(Inbound::Capture(Reply::Screenshot { tab_id: tab, png }));
    });
}

/// The screenshot came back: copied, said in a toast. A check notes it in `BAY_DEV_CLIPBOARD`'s log instead.
fn screenshot_taken(shell: &Shell, tab_id: &str, png: Option<String>, cx: &mut App) {
    let Some(window) = window_of(shell, tab_id) else {
        return;
    };
    crate::platform::answer(
        cx,
        |done| {
            let Some(png) = png else {
                return done(false);
            };
            if let Some(log) = std::env::var_os("BAY_DEV_CLIPBOARD") {
                use std::io::Write;
                done(
                    std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(log)
                        .and_then(|mut f| writeln!(f, "screenshot\t{} bytes of base64", png.len()))
                        .is_ok(),
                );
            } else {
                engine::copy_png(&png, done);
            }
        },
        move |copied, cx| {
            let shown = if copied {
                toast::Toast::new("camera", "Copied Screenshot")
                    .message("The page as it's shown now.")
            } else {
                toast::Toast::new("camera", "Couldn’t Take a Screenshot")
                    .message("The page didn’t paint in time.")
            };
            toast::show(cx, &window, shown);
        },
    );
}

/// Save to Downloads.
pub fn save(shell: &Shell, tab_id: &str, cx: &mut App) {
    let (Some(session), Some(window)) = (
        state(cx).captures.ready(tab_id).cloned(),
        window_of(shell, tab_id),
    ) else {
        return;
    };
    let saved = session
        .image
        .as_ref()
        .and_then(|i| save_to_downloads(&i.path, &session.name));
    close(shell, tab_id, cx);
    saved_toast(cx, &window, saved, "Saved Capture");
}

/// The page the picture came from, for the Library: a web page only, and the part of it that was taken (sourceOf).
fn source_of(
    shell: &Shell,
    tab_id: &str,
    url: &str,
    area: Option<&CaptureArea>,
) -> Option<CaptureSource> {
    let tab = shell.store.tabs.get(tab_id)?;
    web_link(url).then(|| {
        let profile = shell.store.engine_profile(&tab.space_id);
        CaptureSource {
            url: url.to_owned(),
            title: title_of(shell, tab_id).0,
            clip: area.map(|a| {
                [
                    a.x.unwrap_or(a.left),
                    a.y.unwrap_or(a.top),
                    a.width,
                    a.height,
                ]
                .into_iter()
                .map(Into::into)
                .collect()
            }),
            viewport_width: area.map(|a| a.viewport_width.into()),
            viewport_height: area.map(|a| a.viewport_height.into()),
            profile_id: (!profile.is_empty()).then_some(profile),
        }
    })
}

/// Keeps a picture in the Library: a copy outside the temporary captures (saveMedia). Its media, or None in a private
/// window or when the Library couldn't take it.
fn keep_in_library(
    shell: &Shell,
    tab_id: &str,
    image: &CapturedImage,
    name: &str,
    source: Option<CaptureSource>,
    cx: &mut App,
) -> Option<LibraryMedia> {
    let window = window_of(shell, tab_id)?;
    if !bay_runtime::library::lists::public_window(&shell.store, &window) {
        return None;
    }
    let (path, width, height) = crate::library::retain_image(&image.path)?;
    let media = LibraryMedia {
        id: shell.store.new_id("media"),
        name: name.to_owned(),
        path,
        width: f64::from(width).into(),
        height: f64::from(height).into(),
        created_at: shell.store.now().into(),
        source,
    };
    let kept = media.clone();
    crate::library::change(cx, |d| {
        d.add_media(kept);
        true
    })
    .then_some(media)
}

/// Save to Library, or Add to Easel (`to_easel`: the Easel menu, then the capture goes once it's on one).
pub fn to_library(shell: &Entity<Shell>, tab_id: &str, to_easel: bool, cx: &mut App) {
    let Some(session) = state(cx).captures.ready(tab_id).cloned() else {
        return;
    };
    let Some(image) = session.image.clone() else {
        return;
    };
    let (media, window) = {
        let s = shell.read(cx);
        let source = source_of(s, tab_id, &session.url, session.area.as_ref());
        let window = window_of(s, tab_id);
        let s = shell.clone();
        (
            s.update(cx, |s, cx| {
                keep_in_library(s, tab_id, &image, &session.name, source, cx)
            }),
            window,
        )
    };
    let Some(window) = window else {
        return;
    };
    let Some(media) = media else {
        return toast::show(
            cx,
            &window,
            toast::Toast::new(ICON, "Couldn't Save Capture")
                .message("Bay couldn't save the image to Library."),
        );
    };
    if !to_easel {
        shell.update(cx, |s, cx| close(s, tab_id, cx));
        return toast::show(
            cx,
            &window,
            toast::Toast::new("books.vertical", "Saved to Library"),
        );
    }
    let on_easels = |cx: &App| {
        crate::library::state(cx).map_or(0, |s| {
            s.data
                .easels
                .values()
                .flat_map(|e| &e.items)
                .filter(|i| i.path.as_deref() == Some(media.path.as_str()))
                .count()
        })
    };
    let before = on_easels(cx);
    crate::library::choose_easel(shell, &window, &media.id, cx);
    if on_easels(cx) > before {
        shell.update(cx, |s, cx| close(s, tab_id, cx));
    }
}

/// Capture Full Page: the whole page, top to bottom, saved to Downloads at once.
fn full_page(shell: &Shell, tab_id: &str, cx: &mut App) {
    let Some(_) = capturable(shell, tab_id, cx) else {
        return;
    };
    let (Some(live), Some(window)) = (shell.live(tab_id), window_of(shell, tab_id)) else {
        return;
    };
    toast::show(
        cx,
        &window,
        toast::Toast::new(ICON, "Capturing Full Page…").sticky(),
    );
    let shot = Shot {
        full_page: true,
        ..Default::default()
    };
    let (queue, tab) = (shell.queue(), tab_id.to_owned());
    engine::page_image(
        live.page(),
        &shot.options(pixel_ratio(shell, tab_id)),
        move |image| {
            let _ = queue.unbounded_send(Inbound::Capture(Reply::FullPage { tab_id: tab, image }));
        },
    );
}

/// Capture in Portrait (Arc's Portrait Mode): the page as it's shown, at 2×, framed on its space's colours.
fn portrait(shell: &Shell, tab_id: &str, cx: &mut App) {
    let Some(_) = capturable(shell, tab_id, cx) else {
        return;
    };
    let (Some(live), Some(window)) = (shell.live(tab_id), window_of(shell, tab_id)) else {
        return;
    };
    toast::show(
        cx,
        &window,
        toast::Toast::new(ICON, "Capturing in Portrait…").sticky(),
    );
    let zoom = shell
        .store
        .tabs
        .get(tab_id)
        .map_or(1., |t| t.zoom.0)
        .max(0.25);
    let (queue, tab) = (shell.queue(), tab_id.to_owned());
    engine::page_image(
        live.page(),
        &Shot::default().options(PORTRAIT_SCALE * zoom),
        move |image| {
            let _ = queue.unbounded_send(Inbound::Capture(Reply::Portrait { tab_id: tab, image }));
        },
    );
}

/// The theme a tab's window shows its space in, as the app's appearance is now.
fn theme_of(shell: &Shell, tab_id: &str, cx: &App) -> bay_theme::Theme {
    let dark = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    let tab = shell.store.tabs.get(tab_id);
    bay_theme::theme_for(&bay_theme::theme_key(
        &shell.store,
        tab.map(|t| t.window_id.as_str()),
        tab.map(|t| t.space_id.as_str()),
        &bay_theme::LookInputs {
            contrast: crate::a11y::increase_contrast(),
            app_dark: dark,
            ..Default::default()
        },
    ))
}

/// Portrait's shot came back: framed, copied, kept in the Library and saved to Downloads.
fn framed(shell: &Shell, tab_id: &str, image: Option<Value>, cx: &mut App) {
    let Some(window) = window_of(shell, tab_id) else {
        return;
    };
    let Some(shot) = image.as_ref().and_then(CapturedImage::from_json) else {
        return failed_to_paint(cx, &window);
    };
    let theme = theme_of(shell, tab_id, cx);
    let own: Vec<String> = shell
        .store
        .tabs
        .get(tab_id)
        .and_then(|t| shell.store.spaces.get(&t.space_id))
        .and_then(|s| s.theme.clone().flatten())
        .map(|t| t.colors)
        .unwrap_or_default();
    let colors = portrait_colors(&own, &theme.accent, &theme.window_tint[1]);
    let Some(framed) = engine::portrait(&shot.path, &colors, theme.dark)
        .as_ref()
        .and_then(CapturedImage::from_json)
    else {
        return failed_to_paint(cx, &window);
    };
    let name = name_for(shell, tab_id, CaptureKind::Portrait);
    copy_to_clipboard(&framed.path, None, |_| ());
    let url = title_of(shell, tab_id).1;
    let source = source_of(shell, tab_id, &url, None);
    keep_in_library(shell, tab_id, &framed, &name, source, cx);
    let saved = save_to_downloads(&framed.path, &name);
    saved_toast(cx, &window, saved, "Copied Portrait Capture");
}

/// Mark Up opened or left.
pub fn set_markup(tab_id: &str, on: bool, cx: &mut App) {
    if on && !crate::platform::capabilities::CURRENT.capture_rendering {
        return;
    }
    state(cx).captures.set_markup(tab_id, on);
    cx.refresh_windows();
}

/// Mark Up's Done: the marks drawn onto the picture, which takes the capture's place.
pub fn apply_markup(tab_id: &str, marks: &str, pixels_per_point: f64, cx: &mut App) {
    let Some(path) = state(cx)
        .captures
        .ready(tab_id)
        .and_then(|s| s.image.as_ref().map(|i| i.path.clone()))
    else {
        return;
    };
    match engine::markup(&path, marks, pixels_per_point)
        .as_ref()
        .and_then(CapturedImage::from_json)
    {
        Some(image) => state(cx).captures.apply_markup(tab_id, image),
        None => state(cx).captures.set_markup(tab_id, false),
    }
    cx.refresh_windows();
}

/// What the dev harness reads: each tab's capture and each window's toast.
pub fn describe(cx: &App) -> Value {
    let Some(s) = cx.try_global::<CaptureState>() else {
        return serde_json::json!({ "sessions": {}, "toasts": toast::describe(cx), "motionTrace":crate::motion::probe::describe() });
    };
    let sessions: serde_json::Map<String, Value> = s
        .captures
        .tabs()
        .into_iter()
        .filter_map(|tab| {
            let session = s.captures.session(&tab)?;
            let editor = s.layers.get(&tab).and_then(|layer| layer.read(cx).describe_editor(cx));
            let controls = s.layers.get(&tab).map(|layer| layer.read(cx).describe_controls());
            Some((
                tab,
                serde_json::json!({
                    "phase": format!("{:?}", session.phase).to_lowercase(),
                    "editor": editor,
                    "controls":controls,
                    "url": session.url,
                    "name": session.name,
                    "image": session.image.as_ref().map(|i| serde_json::json!({
                        "path": i.path, "width": i.width, "height": i.height,
                    })),
                    "area": session.area.map(|a| serde_json::json!([a.left, a.top, a.width, a.height])),
                }),
            ))
        })
        .collect();
    serde_json::json!({ "sessions": sessions, "toasts": toast::describe(cx), "motionTrace":crate::motion::probe::describe() })
}

/// A check's step (`{"app": "capture", "dev": {…}}`): `{"begin": tab}`, `{"message": tab, "data": {…}}` as the page's
/// selection sends it, `{"copy" | "save" | "library" | "retake" | "close" | "markup": tab}`, `{"fullPage" | "portrait" |
/// "quote" | "share" | "screenshot": tab}`, or `{"quoteCard": {text, title, url, colors, dark}}` (rendered only, its file
/// in the log). Steps that copy run only while `BAY_DEV_CLIPBOARD` keeps copies off the clipboard; a test instance only
/// notes what it would share.
pub fn dev(shell: &Shell, dev: &Value, cx: &mut gpui::Context<Shell>) {
    if let Some(on) = dev["motionTrace"].as_bool() {
        crate::motion::probe::enable(on);
    }
    if let Some(fixture) = dev
        .get("fixture")
        .filter(|_| std::env::var_os("BAY_BACKGROUND").is_some())
    {
        let Some(tab) = fixture["tab"]
            .as_str()
            .filter(|id| shell.store.tabs.contains_key(*id))
        else {
            return;
        };
        let Some(image) = CapturedImage::from_json(&fixture["image"]) else {
            return;
        };
        let Some(root) = std::env::var_os("BAY_DATA_DIR") else {
            return;
        };
        if !std::path::Path::new(&image.path).starts_with(root) {
            return;
        }
        let captures = &mut state(cx).captures;
        let url = shell.store.tabs.get(tab).map_or("", |tab| tab.url.as_str());
        let generation = captures.start_selecting(tab, url);
        captures.installed(tab, generation, false);
        captures.shot(tab, generation, Some(image), None, "Parity Capture".into());
        if fixture["markup"] == true {
            captures.set_markup(tab, true);
        }
        cx.refresh_windows();
        return;
    }
    if let Some(args) = dev.get("editor") {
        if let Some(layer) = args["tab"]
            .as_str()
            .and_then(|tab| cx.try_global::<CaptureState>()?.layers.get(tab))
            .cloned()
        {
            layer.update(cx, |layer, cx| layer.dev_editor(args, cx));
        }
        return;
    }
    let tab = |k: &str| dev.get(k).and_then(Value::as_str).map(str::to_owned);
    let off_clipboard = std::env::var_os("BAY_DEV_CLIPBOARD").is_some();
    if let Some(t) = tab("begin") {
        begin(shell, &t, None, cx);
    } else if let Some(t) = tab("message") {
        let payload = serde_json::json!({ "kind": "capture", "data": dev.get("data").cloned().unwrap_or_default() });
        page_message(shell, &t, &payload, cx);
    } else if let Some(t) = tab("copy").filter(|_| off_clipboard) {
        copy(shell, &t, cx);
    } else if let Some(t) = tab("save") {
        save(shell, &t, cx);
    } else if let Some(t) = tab("library") {
        let entity = cx.entity();
        cx.defer(move |cx| to_library(&entity, &t, false, cx));
    } else if let Some(t) = tab("retake") {
        retake(shell, &t, cx);
    } else if let Some(t) = tab("close") {
        close(shell, &t, cx);
    } else if let Some(t) = tab("markup") {
        set_markup(&t, true, cx);
    } else if let Some(t) = tab("fullPage") {
        full_page(shell, &t, cx);
    } else if let Some(t) = tab("portrait").filter(|_| off_clipboard) {
        portrait(shell, &t, cx);
    } else if let Some(t) = tab("share") {
        let entity = cx.entity();
        cx.defer(move |cx| share(&entity, &t, cx));
    } else if let Some(t) = tab("screenshot").filter(|_| off_clipboard) {
        screenshot(shell, &t);
    } else if let Some(t) = tab("quote").filter(|_| off_clipboard) {
        share_selection_quote(shell, &t, cx);
    } else if let Some(card) = dev.get("quoteCard") {
        let text = |k: &str| {
            card.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let colors: Vec<String> = card
            .get("colors")
            .and_then(Value::as_array)
            .map(|c| {
                c.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let made = quote::render(&bay_runtime::capture::quote::QuoteCard {
            text: text("text"),
            title: text("title"),
            url: text("url"),
            colors,
            dark: card.get("dark").and_then(Value::as_bool).unwrap_or(false),
        });
        eprintln!("bay-dev quote card: {:?}", made.map(|i| i.path));
    }
}
