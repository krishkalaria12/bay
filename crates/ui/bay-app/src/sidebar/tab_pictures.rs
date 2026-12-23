//! The last picture of each tab's page (lib/tabThumbnails.ts), for the hover card of a tab that isn't on screen: a
//! page out of view isn't painted, so it can't be captured then. Taken once a window has shown a tab for a moment
//! (and dropped when it shows another by then); memory only, never for private windows, the most recent few.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use gpui::{Context, Image, ImageFormat};

use crate::app::Shell;

/// How long a tab is shown before its picture is taken (PICTURE_SETTLE_MS).
const SETTLE: Duration = Duration::from_millis(1500);
/// How many pictures are kept (MAX_TAB_PICTURES).
const KEEP: usize = 40;
/// The capture's scale (enrichmentService's capturePicture(0.25)).
const SCALE: f64 = 0.25;

/// A page's picture and its frame's size in points.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<Image>,
    pub width: f32,
    pub height: f32,
}

struct Shown {
    tab: String,
    url: String,
    // Dropping the task cancels the timer or discards a late capture result.
    _capture: gpui::Task<()>,
}

thread_local! {
    /// The pictures, the most recent last.
    static PICTURES: RefCell<Vec<(String, Picture)>> = const { RefCell::new(Vec::new()) };
    /// Each window's shown tab and its address, as last seen.
    static SHOWN: RefCell<HashMap<String, Shown>> = RefCell::new(HashMap::new());
}

/// The tab's last picture.
pub fn last_picture(tab_id: &str) -> Option<Picture> {
    PICTURES.with_borrow(|p| {
        p.iter()
            .find(|(id, _)| id == tab_id)
            .map(|(_, pic)| pic.clone())
    })
}

fn remember(tab_id: &str, picture: Picture, cx: &mut gpui::App) {
    let dropped: Vec<(String, Picture)> = PICTURES.with_borrow_mut(|p| {
        let mut dropped: Vec<_> = p.extract_if(.., |(id, _)| id == tab_id).collect();
        p.push((tab_id.to_owned(), picture));
        let over = p.len().saturating_sub(KEEP);
        dropped.extend(p.drain(..over));
        dropped
    });
    release(dropped, cx);
}

/// Pictures let go: GPUI forgets their decoded images too.
fn release(dropped: Vec<(String, Picture)>, cx: &mut gpui::App) {
    for (_, picture) in dropped {
        picture.image.remove_asset(cx);
    }
}

/// A capture's answer (`{data, frame}`) as a picture.
fn parse(answer: &str) -> Option<Picture> {
    let value: serde_json::Value = serde_json::from_str(answer).ok()?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.get("data")?.as_str()?)
        .ok()?;
    let frame = value.get("frame")?.as_array()?;
    let size = |i: usize| frame.get(i).and_then(|v| v.as_f64()).unwrap_or(0.) as f32;
    Some(Picture {
        image: Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)),
        width: size(2),
        height: size(3),
    })
}

/// The tab the window shows, if it's the one asked for (shownTab).
fn shown(shell: &Shell, window_id: &str, tab_id: &str) -> bool {
    shell.store.active_tab_id_ref(window_id, None) == Some(tab_id)
}

/// The store changed (startTabPictures): a tab a window just shows, or the shown one gone to another page, is
/// photographed once it has settled. Pictures of closed tabs go.
pub fn follow(shell: &Shell, cx: &mut Context<Shell>) {
    let b = &shell.store;
    SHOWN.with_borrow_mut(|seen| {
        if shell.battery_saver_active()
            || shell.lifecycle.system.pressure == bay_runtime::lifecycle::Pressure::Critical
        {
            // Cancel pending captures. On resume, photograph the current pages afresh.
            seen.clear();
            return;
        }
        seen.retain(|w, _| b.windows.contains_key(w));
        for (window_id, w) in &b.windows {
            let Some(tab) = b
                .active_tab_id_ref(window_id, None)
                .and_then(|id| b.tabs.get(id))
                .filter(|t| {
                    !w.incognito
                        && !w.is_small()
                        && !bay_state::store::is_incognito_space(&t.space_id)
                        && !t.url.is_empty()
                        && bay_state::model::internal_page_of(t.destination()).is_none()
                })
            else {
                seen.remove(window_id);
                continue;
            };
            if seen
                .get(window_id)
                .is_some_and(|s| s.tab == tab.id && s.url == tab.url)
            {
                continue;
            }
            seen.insert(
                window_id.clone(),
                Shown {
                    tab: tab.id.clone(),
                    url: tab.url.clone(),
                    _capture: capture(window_id.clone(), tab.id.clone(), cx),
                },
            );
        }
    });
    let closed: Vec<(String, Picture)> = PICTURES.with_borrow_mut(|p| {
        p.extract_if(.., |(id, _)| !b.tabs.contains_key(id))
            .collect()
    });
    release(closed, cx);
    super::site_preview::forget_closed(b);
}

fn capture(window_id: String, tab_id: String, cx: &mut Context<Shell>) -> gpui::Task<()> {
    cx.spawn(async move |shell, cx| {
        cx.background_executor().timer(SETTLE).await;
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        let asked = shell.update(cx, |shell, _| {
            if shell.lifecycle.system.pressure == bay_runtime::lifecycle::Pressure::Critical {
                return None;
            }
            let live = shell
                .live(&tab_id)
                .filter(|_| shown(shell, &window_id, &tab_id))?;
            live.page().capture_picture(SCALE, move |answer| {
                let _ = tx.send(answer);
            });
            Some(())
        });
        if !matches!(asked, Ok(Some(()))) {
            return;
        }
        let Some(picture) = rx.await.ok().flatten().as_deref().and_then(parse) else {
            return;
        };
        // The window shows another tab now: the picture would be of a tab that isn't there.
        let _ = shell.update(cx, |shell, cx| {
            if shown(shell, &window_id, &tab_id) {
                remember(&tab_id, picture, cx);
            }
        });
    })
}
