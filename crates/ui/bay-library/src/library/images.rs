//! The visible cards and recent previews own their thumbnails. Multiple views of a path share
//! one load, and closing the last view releases both the decoded pixels and their atlas entries.

mod visible;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, RenderImage, Window};
use visible::Images;

const EDGE: u32 = 512;

pub fn file_there(path: &str, cx: &mut App) -> bool {
    let there = bay_parts::file_presence::file_there(path, cx);
    if !there {
        forget(path, cx);
    }
    there
}

/// A removed source must not repopulate the cache when its pending loads complete.
pub fn forget(path: &str, cx: &mut App) {
    cx.default_global::<Images>().forget(path);
}

pub fn get(path: &str, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    let (slot, start) = cx.default_global::<Images>().claim(path)?;
    if start {
        let owner = Rc::downgrade(&slot);
        let path = path.to_owned();
        let task = cx.background_executor().spawn(async move { decode(&path) });
        cx.spawn(async move |cx| {
            let image = task.await;
            cx.update(|cx| {
                cx.default_global::<Images>().finish(owner, image);
                // The test window can draw behind another window. Wake it even on failure.
                cx.refresh_windows();
            });
        })
        .detach();
    }
    let image = slot.image.get().cloned().flatten();
    window.use_keyed_state(("library-thumbnail", slot.id), cx, |_, cx| {
        let key = path.to_owned();
        cx.on_release(move |slot, cx| {
            if let Some(image) = cx.default_global::<Images>().release(&key, slot) {
                cx.drop_image(image, None);
            }
        })
        .detach();
        slot
    });
    image
}

fn decode(path: &str) -> Option<Arc<RenderImage>> {
    let mut image = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .thumbnail(EDGE, EDGE)
        .into_rgba8();
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}
