//! Pictures of the shared controls (`bay://design`), and how much one differs from the picture kept for it
//! (scripts/gpui/control-pictures.mjs). Development builds only.

use bay_widgets::ui::gallery::{self, Shown};
use gpui::App;
use image::{Rgba, RgbaImage, imageops};
use serde_json::{Value, json};

/// How far apart a channel must be to count. Graphics chips smooth edges a little differently.
const NOTICED: u8 = 24;

/// `{"part": "Buttons", "dark": true, "page": 0}` shows that part of the gallery; with `"save"` also writes a picture of
/// it to that path, and with `"kept"` compares it with the one there, marking what differs in `"marked"`.
pub(crate) fn dev(command: &Value, cx: &mut App) -> Value {
    let Some(part) = command["part"].as_str() else {
        return json!({"parts": gallery::parts().collect::<Vec<_>>()});
    };
    let Some(shown) = gallery::show(command, cx) else {
        return json!({"error": format!("no gallery is open, or it has no part {part}")});
    };
    let Some(path) = command["save"].as_str() else {
        return json!({"pages": shown.pages});
    };
    match save(&shown, path, command, cx) {
        Ok(differs) => json!({"pages": shown.pages, "differs": differs}),
        Err(error) => json!({"error": error.to_string()}),
    }
}

/// Writes the picture to `path`, and says how many pixels differ from the one kept, if there's one.
fn save(shown: &Shown, path: &str, command: &Value, cx: &mut App) -> anyhow::Result<Option<usize>> {
    let picture = take(shown, cx)?;
    picture.save(path)?;
    let Some(kept) = command["kept"].as_str() else {
        return Ok(None);
    };
    let (differs, marked) = differences(&picture, &image::open(kept)?.into_rgba8());
    if let (true, Some(path)) = (differs > 0, command["marked"].as_str()) {
        marked.save(path)?;
    }
    Ok(Some(differs))
}

/// The gallery as last drawn, a pixel to a point, so a sharper display makes the same size of picture.
fn take(shown: &Shown, cx: &mut App) -> anyhow::Result<RgbaImage> {
    let window = shown.window;
    let mut picture = window.update(cx, |_, window, _| {
        window.render_to_image(1. / window.scale_factor())
    })??;
    let (at, size) = (shown.bounds.origin, shown.bounds.size);
    let [x, y, width, height] =
        [at.x, at.y, size.width, size.height].map(|side| f32::from(side).round() as u32);
    Ok(imageops::crop(&mut picture, x, y, width, height).to_image())
}

/// How many pixels differ from the picture kept, and the new one faded with those in red.
fn differences(new: &RgbaImage, kept: &RgbaImage) -> (usize, RgbaImage) {
    let mut count = 0;
    let marked = RgbaImage::from_fn(
        new.width().max(kept.width()),
        new.height().max(kept.height()),
        |x, y| match (new.get_pixel_checked(x, y), kept.get_pixel_checked(x, y)) {
            (Some(now), Some(then)) if same(now, then) => {
                Rgba(now.0.map(|channel| 255 - (255 - channel) / 4))
            }
            _ => {
                count += 1;
                Rgba([255, 0, 0, 255])
            }
        },
    );
    (count, marked)
}

fn same(one: &Rgba<u8>, other: &Rgba<u8>) -> bool {
    one.0
        .iter()
        .zip(other.0)
        .all(|(one, other)| one.abs_diff(other) <= NOTICED)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAY: Rgba<u8> = Rgba([128, 128, 128, 255]);

    #[test]
    fn counts_what_moved_and_not_a_softer_edge() {
        let kept = RgbaImage::from_pixel(4, 4, GRAY);
        let mut new = kept.clone();
        new.put_pixel(0, 0, Rgba([140, 128, 128, 255]));
        assert_eq!(differences(&new, &kept).0, 0);
        new.put_pixel(1, 2, Rgba([255, 128, 128, 255]));
        let (count, marked) = differences(&new, &kept);
        assert_eq!(count, 1);
        assert_eq!(*marked.get_pixel(1, 2), Rgba([255, 0, 0, 255]));
    }

    #[test]
    fn a_picture_of_another_size_differs() {
        let kept = RgbaImage::from_pixel(4, 4, GRAY);
        let new = RgbaImage::from_pixel(4, 5, GRAY);
        assert_eq!(differences(&new, &kept).0, 4);
    }
}
