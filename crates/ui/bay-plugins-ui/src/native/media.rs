//! Images come only from the validated inline PNG budget. Decode outside the
//! render pass and release the atlas allocation when the element disappears.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{Bounds, ObjectFit, RenderImage, canvas, fill, img, point, size};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Cursor,
    sync::Arc,
};

struct Picture {
    image: Option<Arc<RenderImage>>,
    _decode: gpui::Task<()>,
}

fn decode(data: &str) -> Option<Arc<RenderImage>> {
    let bytes = STANDARD.decode(data).ok()?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let mut buffer = reader.decode().ok()?.into_rgba8();
    for pixel in buffer.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

fn number(node: &Value, key: &str) -> f32 {
    node[key].as_f64().unwrap_or_default() as f32
}

pub(super) fn picture(
    node: &Value,
    id: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let data = text(node, "data");
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    let key = SharedString::from(format!("{id}/{}", hasher.finish()));
    let state = window.use_keyed_state(key, cx, |_, cx| {
        cx.on_release(|s: &mut Picture, cx| {
            if let Some(image) = s.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        let data = data.to_owned();
        let task = cx.spawn(async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move { decode(&data) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.image = decoded;
                cx.notify();
            });
        });
        Picture {
            image: None,
            _decode: task,
        }
    });
    div()
        .id(id)
        .role(Role::Image)
        .aria_label(SharedString::from(text(node, "label").to_owned()))
        .w(px(number(node, "width")))
        .h(px(number(node, "height")))
        .max_w_full()
        .when_some(state.read(cx).image.clone(), |d, image| {
            d.child(img(image).size_full().object_fit(ObjectFit::Contain))
        })
        .into_any_element()
}

pub(super) fn drawing(view: &View, node: &Value) -> AnyElement {
    let shapes = node["shapes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            (
                number(s, "x"),
                number(s, "y"),
                number(s, "width"),
                number(s, "height"),
                view.ink(s),
                s["type"] == "circle",
            )
        })
        .collect::<Vec<_>>();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for (x, y, w, h, ink, round) in shapes {
                let width = bounds.size.width * w;
                let height = bounds.size.height * h;
                let origin = bounds.origin + point(bounds.size.width * x, bounds.size.height * y);
                let mut quad = if round {
                    let diameter = width.min(height);
                    let center =
                        origin + point((width - diameter) * 0.5, (height - diameter) * 0.5);
                    fill(Bounds::new(center, size(diameter, diameter)), ink)
                } else {
                    fill(Bounds::new(origin, size(width, height)), ink)
                };
                if round {
                    quad.corner_radii = (width.min(height) * 0.5).into();
                }
                window.paint_quad(quad);
            }
        },
    )
    .w(px(number(node, "width")))
    .max_w_full()
    .h(px(number(node, "height")))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder as _;

    fn png(width: u32) -> String {
        let mut bytes = vec![];
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                &[1, 2, 3, 4].repeat(width as usize),
                width,
                1,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        STANDARD.encode(bytes)
    }

    #[test]
    fn inline_images_use_bgra_and_reject_large_or_invalid_payloads() {
        let image = decode(&png(1)).unwrap();
        assert_eq!(image.as_bytes(0), Some([3, 2, 1, 4].as_slice()));
        assert!(decode(&png(513)).is_none());
        assert!(decode("????").is_none());
        assert!(decode(&STANDARD.encode("not png")).is_none());
    }
}
