//! Live author images, fetched without browser cookies and decoded off the UI thread.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::sync::Arc;

use base64::Engine;
use bay_runtime::site::avatar::{MAX_BYTES, request};
use gpui::{App, RenderImage};
use serde_json::{Value, json};

const CACHE_SIZE: usize = 64;
const CONCURRENCY: usize = 4;
const MAX_DIMENSION: u32 = 1024;

struct Entry {
    uri: String,
    loading: bool,
    image: Option<Arc<RenderImage>>,
}

thread_local! {
    static CACHE: RefCell<VecDeque<Entry>> = const { RefCell::new(VecDeque::new()) };
}

fn decode(answer: Option<String>) -> Option<image::RgbaImage> {
    let answer: Value = serde_json::from_str(answer.as_deref()?).ok()?;
    let status = answer.get("status")?.as_u64()?;
    if answer.get("error").is_some() || !(200..300).contains(&status) {
        return None;
    }
    let encoded = answer.get("bodyBase64")?.as_str()?;
    if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::WebP
            | image::ImageFormat::Gif
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode().ok()?.thumbnail(64, 64).into_rgba8();
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(image)
}

/// The cached image, or initials until its first anonymous request finishes.
pub fn image(uri: &str, cx: &mut App) -> Option<Arc<RenderImage>> {
    let inline = uri.strip_prefix("data:image/png;base64,");
    if inline.is_some_and(|data| data.len() > MAX_BYTES.div_ceil(3) * 4) {
        return None;
    }
    let spec = if inline.is_none() {
        Some(request(uri)?)
    } else {
        None
    };
    let key = if inline.is_some() {
        let mut hash = DefaultHasher::new();
        uri.hash(&mut hash);
        format!("inline:{:x}", hash.finish())
    } else {
        uri.to_owned()
    };
    let mut cached = None;
    let start = CACHE.with_borrow_mut(|cache| {
        if let Some(index) = cache.iter().position(|e| e.uri == key) {
            if let Some(entry) = cache.remove(index) {
                cached = entry.image.clone();
                cache.push_back(entry);
            }
            return false;
        }
        if cache.iter().filter(|e| e.loading).count() >= CONCURRENCY {
            return false;
        }
        if cache.len() == CACHE_SIZE {
            if let Some(index) = cache.iter().position(|e| !e.loading) {
                cache.remove(index);
            } else {
                return false;
            }
        }
        true
    });
    if !start {
        return cached;
    }
    CACHE.with_borrow_mut(|cache| {
        cache.push_back(Entry {
            uri: key.clone(),
            loading: true,
            image: None,
        })
    });
    let (send, receive) = futures::channel::oneshot::channel();
    if let Some(inline) = inline {
        let _ = send.send(Some(json!({"status":200,"bodyBase64":inline}).to_string()));
    } else if let Some(spec) = spec {
        bay_platform::net::request_cancellable(&spec.to_string(), move |answer| {
            let _ = send.send(answer);
        });
    }
    let uri = key;
    cx.spawn(async move |cx| {
        let answer = receive.await.ok().flatten();
        let image = cx
            .background_executor()
            .spawn(async move { decode(answer) })
            .await;
        cx.update(|cx| {
            CACHE.with_borrow_mut(|cache| {
                if let Some(entry) = cache.iter_mut().find(|e| e.uri == uri) {
                    entry.loading = false;
                    entry.image = image
                        .map(|image| Arc::new(RenderImage::new(vec![image::Frame::new(image)])));
                }
            });
            cx.refresh_windows();
        });
    })
    .detach();
    None
}

/// The fixture harness can distinguish an image decoded from one still showing initials.
#[cfg(feature = "harness")]
pub fn describe() -> Value {
    CACHE.with_borrow(|cache| {
        json!(
            cache
                .iter()
                .map(|entry| json!({
                    "uri": entry.uri,
                    "loading": entry.loading,
                    "decoded": entry.image.is_some(),
                    "bytes": entry.image.as_ref().and_then(|image| image.as_bytes(0)).map_or(0, <[u8]>::len),
                }))
                .collect::<Vec<_>>()
        )
    })
}
