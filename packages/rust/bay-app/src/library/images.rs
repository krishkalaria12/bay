//! Thumbnail loads invalidate the Library even when its test window draws behind another window.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Global, RenderImage};

#[derive(Default)]
struct Images(HashMap<String, Option<Arc<RenderImage>>>);
impl Global for Images {}

pub fn get(path: &str, cx: &mut App) -> Option<Arc<RenderImage>> {
    if let Some(image) = cx.default_global::<Images>().0.get(path) {
        return image.clone();
    }
    cx.default_global::<Images>()
        .0
        .insert(path.to_owned(), None);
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
        let image = task.await;
        cx.update(|cx| {
            cx.default_global::<Images>().0.insert(path, image);
            cx.refresh_windows();
        });
    })
    .detach();
    None
}
