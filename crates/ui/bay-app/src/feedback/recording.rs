//! Record one regular Bay window only. GPUI excludes native page surfaces.
//! We also mask the whole page card (including internal pages) by default.
//! A separate, explicit choice allows the current page to supply its pixels.
use super::{Cx, File, Pane, SettingsWindow};
use crate::{app::Shell, window::BrowserWindow};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bay_state::store::is_incognito_space;
use futures::channel::oneshot;
use gpui::{Context, Window};
use image::{
    Delay, Frame, RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

struct Snapshot {
    image: RgbaImage,
    scale: f64,
    pages: Vec<PagePicture>,
}

/// A page asked for its picture. A page that moves to another window gets a new token.
struct PagePicture {
    tab: String,
    token: u64,
    reply: oneshot::Receiver<Option<String>>,
}

/// The tabs whose page may be drawn in a recording of `window`. A split can be open in two windows, but each of its
/// pages is in one of them at a time.
fn recordable<'a>(
    window: &str,
    shown: Vec<String>,
    window_of: impl Fn(&str) -> Option<&'a str>,
    private: impl Fn(&str) -> bool,
) -> Vec<String> {
    shown
        .into_iter()
        .filter(|tab| window_of(tab) == Some(window) && !private(tab))
        .collect()
}

fn recordable_in(shell: &Shell, window: &str, tabs: Vec<String>) -> Vec<String> {
    recordable(
        window,
        tabs,
        |tab| shell.page_window(tab),
        |tab| {
            shell
                .store
                .tabs
                .get(tab)
                .is_none_or(|t| is_incognito_space(&t.space_id))
        },
    )
}

fn snapshot(
    view: &BrowserWindow,
    window: &Window,
    cx: &Context<BrowserWindow>,
    include_pages: bool,
) -> Option<Snapshot> {
    let shell = view.shell.read(cx);
    if shell.store.windows.get(&view.id)?.incognito {
        return None;
    }
    let size = window.viewport_size();
    let width = f32::from(size.width);
    let height = f32::from(size.height);
    if width < 1. || height < 1. {
        return None;
    }
    let scale = (480. / width).min(270. / height).min(1.);
    let mut image = window.render_to_image(scale / window.scale_factor()).ok()?;
    let mut pages = Vec::new();
    if include_pages {
        for tab in recordable_in(shell, &view.id, shell.shown_tabs(&view.id)) {
            if let Some(live) = shell.live(&tab) {
                let (tx, reply) = oneshot::channel();
                live.page().capture_picture(f64::from(scale), move |reply| {
                    let _ = tx.send(reply);
                });
                pages.push(PagePicture {
                    token: live.token(),
                    tab,
                    reply,
                });
            }
        }
    } else {
        let (sidebar, top, right) = view.report_bands;
        let side = (sidebar * scale).floor() as u32;
        let top = (top * scale).floor() as u32;
        let edge = image.width().saturating_sub(side);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            if y >= top && if right { x < edge } else { x >= side } {
                *pixel = image::Rgba([0, 0, 0, 255]);
            }
        }
    }
    Some(Snapshot {
        image,
        scale: f64::from(scale),
        pages,
    })
}

/// Drops the pages that left the window since they were asked.
fn keep_present(view: &BrowserWindow, cx: &Context<BrowserWindow>, pages: &mut Vec<PagePicture>) {
    let shell = view.shell.read(cx);
    pages.retain(|page| {
        shell
            .live(&page.tab)
            .is_some_and(|l| l.token() == page.token)
            && !recordable_in(shell, &view.id, vec![page.tab.clone()]).is_empty()
    });
}

fn overlay(image: &mut RgbaImage, scale: f64, reply: &str) -> Option<()> {
    let value: serde_json::Value = serde_json::from_str(reply).ok()?;
    let raw = STANDARD.decode(value["data"].as_str()?).ok()?;
    let page = image::load_from_memory(&raw).ok()?;
    let [x, y, w, h]: [f64; 4] = serde_json::from_value(value["frame"].clone()).ok()?;
    if w <= 0. || h <= 0. {
        return None;
    }
    let page = page.thumbnail_exact(
        (w * scale).round().clamp(1., 480.) as u32,
        (h * scale).round().clamp(1., 270.) as u32,
    );
    image::imageops::overlay(
        image,
        &page.to_rgba8(),
        (x * scale).round() as i64,
        (y * scale).round() as i64,
    );
    Some(())
}

fn encode(frames: Vec<Frame>) -> Option<File> {
    if frames.is_empty() {
        return None;
    }
    let mut bytes = Vec::new();
    {
        let mut writer = GifEncoder::new_with_speed(&mut bytes, 15);
        writer.set_repeat(Repeat::Infinite).ok()?;
        writer.encode_frames(frames).ok()?;
    }
    let preview = Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Gif,
        bytes.clone(),
    ));
    let mut file = File::new(
        "bay-window.gif",
        "recording",
        bytes,
        "Bay window recording".into(),
    );
    file.preview = Some(preview);
    Some(file)
}

pub(super) fn toggle(view: &mut SettingsWindow, cx: &mut Cx) {
    let Some(draft) = view.slot::<Pane>().as_mut() else {
        return;
    };
    if draft.recording {
        draft.recording = false;
        draft.status = Some("Preparing preview…");
        cx.notify();
        return;
    }
    let current = view.host.store(cx).resolve_window_id(None);
    let Some(target) = cx
        .windows()
        .into_iter()
        .filter_map(|w| w.downcast::<BrowserWindow>())
        .find(|w| w.read(cx).is_ok_and(|v| current.as_ref() == Some(&v.id)))
    else {
        if let Some(draft) = view.slot::<Pane>().as_mut() {
            draft.status = Some("Open a regular Bay window to start recording.");
            cx.notify();
        }
        return;
    };
    let Some(draft) = view.slot::<Pane>().as_mut() else {
        return;
    };
    let id = draft.title.entity_id();
    let include = draft.include_pages;
    draft.busy = true;
    draft.recording = true;
    draft.status = Some("Recording the Bay window. Return here to stop and preview.");
    cx.notify();
    cx.spawn(async move |this, cx| {
        let mut frames = vec![];
        let start = Instant::now();
        while frames.len() < 60 && start.elapsed() < Duration::from_secs(60) {
            let recording = this.update(cx, |view, _| {
                view.slot::<Pane>()
                    .as_ref()
                    .is_some_and(|d| d.recording && d.title.entity_id() == id)
            });
            if !recording.unwrap_or(false) {
                break;
            }
            let tick = Instant::now();
            let image = target.update(cx, |view, window, cx| snapshot(view, window, cx, include));
            let Ok(Some(mut snap)) = image else { break };
            // A closed page or a slow callback should never hold up Stop.
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let checked = target.update(cx, |view, _, cx| keep_present(view, cx, &mut snap.pages));
            if checked.is_err() {
                break;
            }
            let frame = cx
                .background_executor()
                .spawn(async move {
                    for mut page in snap.pages {
                        if let Ok(Some(Some(reply))) = page.reply.try_recv() {
                            overlay(&mut snap.image, snap.scale, &reply);
                        }
                    }
                    let mut canvas = RgbaImage::from_pixel(480, 270, image::Rgba([0, 0, 0, 255]));
                    image::imageops::overlay(&mut canvas, &snap.image, 0, 0);
                    let delay = tick.elapsed().as_millis().min(60000) as u32;
                    Frame::from_parts(canvas, 0, 0, Delay::from_numer_denom_ms(delay, 1))
                })
                .await;
            frames.push(frame);
        }
        let file = cx
            .background_executor()
            .spawn(async move { encode(frames) })
            .await;
        let _ = this.update(cx, |view, cx| {
            if let Some(d) = view.slot::<Pane>().as_mut()
                && d.title.entity_id() == id
            {
                d.recording = false;
                d.busy = false;
                if let Some(file) = file {
                    d.files.push(file);
                    d.status = Some("Review the recording before sending.");
                } else {
                    d.status = Some("Couldn’t record this window. Try a regular Bay window.");
                }
                cx.notify();
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::recordable;

    #[test]
    fn a_recording_takes_only_the_pages_in_its_own_window() {
        let shown = || {
            ["here", "there", "asleep", "secret"]
                .map(String::from)
                .to_vec()
        };
        let window_of = |tab: &str| match tab {
            "here" | "secret" => Some("a"),
            "there" => Some("b"),
            _ => None,
        };
        let private = |tab: &str| tab == "secret";
        assert_eq!(recordable("a", shown(), window_of, private), ["here"]);
        assert_eq!(recordable("b", shown(), window_of, private), ["there"]);
        assert!(recordable("c", shown(), window_of, private).is_empty());
    }
}
