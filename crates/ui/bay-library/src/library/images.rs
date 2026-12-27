//! Thumbnail loads invalidate the Library even when its test window draws behind another window.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Global, RenderImage};

enum Thumbnail {
    Loading(Arc<()>),
    Failed,
    Ready(Arc<RenderImage>),
}

#[derive(Default)]
struct Images(HashMap<String, Thumbnail>);
impl Global for Images {}

/// Whether the image's file is there. A failed thumbnail of a missing one is let go, to load once the file is back.
pub fn file_there(path: &str, cx: &mut App) -> bool {
    let there = bay_parts::file_presence::file_there(path, cx);
    if !there {
        let images = &mut cx.default_global::<Images>().0;
        if matches!(images.get(path), Some(Thumbnail::Failed)) {
            images.remove(path);
        }
    }
    there
}

/// A removed source must not repopulate the cache when its pending loads complete.
pub fn forget(path: &str, cx: &mut App) {
    cx.default_global::<Images>().0.remove(path);
}

pub fn get(path: &str, cx: &mut App) -> Option<Arc<RenderImage>> {
    if let Some(image) = cx.default_global::<Images>().0.get(path) {
        return match image {
            Thumbnail::Ready(image) => Some(image.clone()),
            Thumbnail::Loading(_) | Thumbnail::Failed => None,
        };
    }
    let ticket = Arc::new(());
    cx.default_global::<Images>()
        .0
        .insert(path.to_owned(), Thumbnail::Loading(ticket.clone()));
    let path = path.to_owned();
    let input = path.clone();
    let task = cx.background_executor().spawn(async move {
        let mut image = image::ImageReader::open(&input)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?
            .thumbnail(512, 512)
            .into_rgba8();
        for pixel in image.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
    });
    cx.spawn(async move |cx| {
        let image = task.await.map_or(Thumbnail::Failed, Thumbnail::Ready);
        cx.update(|cx| {
            let images = &mut cx.default_global::<Images>().0;
            if !matches!(images.get(&path), Some(Thumbnail::Loading(t)) if Arc::ptr_eq(&ticket, t))
            {
                return;
            }
            images.insert(path, image);
            cx.refresh_windows();
        });
    })
    .detach();
    None
}
