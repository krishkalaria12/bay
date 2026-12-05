//! An Easel's files (EaselFiles in ios/Easel.swift, components/library/export.ts): its picture rendered to PNG (the
//! runtime's SVG through resvg), Export PNG and Export as HTML… saved in Downloads, and images kept in the Library's
//! own folder before they go on the canvas.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use bay_runtime::easel::editor::RetainedImage;
use bay_runtime::easel::export::{Png, html, picture};
use bay_runtime::library::doc::Easel;
use gpui::Window;
use resvg::{tiny_skia, usvg};

use super::paint::{image_shown, measure};

/// The system's fonts, read once for every export.
fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db.set_sans_serif_family("Helvetica Neue");
            Arc::new(db)
        })
        .clone()
}

/// The Easel as PNG bytes and its size (EaselDrawing.render); none when there's nothing to draw.
pub fn render_png(doc: &Easel, window: &Window) -> Option<(Vec<u8>, u32, u32)> {
    let measure = |text: &str, size: f64| measure(window, text, size);
    let shown = picture(doc, &image_shown, &measure)?;
    let options = usvg::Options {
        fontdb: fonts(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&shown.svg, &options).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(shown.width, shown.height)?;
    let scale_x = shown.width as f32 / tree.size().width();
    let scale_y = shown.height as f32 / tree.size().height();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );
    Some((pixmap.encode_png().ok()?, shown.width, shown.height))
}

fn downloads() -> Result<PathBuf, String> {
    crate::library::downloads_dir().ok_or_else(|| "Bay couldn't write to Downloads.".to_owned())
}

/// Export PNG: the picture in Downloads, named for the Easel (writeEaselPNG); its path.
pub fn export_png(doc: &Easel, window: &Window) -> Result<PathBuf, String> {
    let (png, ..) = render_png(doc, window).ok_or("Try again after the images finish loading.")?;
    let title: String = doc.title.chars().take(120).collect();
    let name = if title.trim().is_empty() {
        "Untitled Easel".to_owned()
    } else {
        title
    };
    let path = crate::library::free_path(&downloads()?, &name, "png");
    std::fs::write(&path, png).map_err(|_| "Bay couldn't write to Downloads.".to_owned())?;
    Ok(path)
}

/// Share PNG…: the picture in a temporary file for the share sheet, which shares it under the Easel's name.
pub fn share_png(doc: &Easel, window: &Window) -> Result<PathBuf, String> {
    let (png, ..) = render_png(doc, window).ok_or("Try again after the images finish loading.")?;
    let dir = std::env::temp_dir().join("Bay Easel Shares");
    std::fs::create_dir_all(&dir).map_err(|_| "Bay couldn't prepare the image.".to_owned())?;
    let path = dir.join(format!("{}.png", super::fresh_id()));
    std::fs::write(&path, png).map_err(|_| "Bay couldn't prepare the image.".to_owned())?;
    Ok(path)
}

/// The picture as a share or an HTML page carries it; none for an empty canvas.
pub fn embedded_png(doc: &Easel, window: &Window) -> Result<Option<Png>, String> {
    if doc.items.is_empty() {
        return Ok(None);
    }
    let (png, width, height) =
        render_png(doc, window).ok_or("Couldn't render this Easel. Try again.")?;
    Ok(Some(Png {
        base64: base64::engine::general_purpose::STANDARD.encode(png),
        width,
        height,
    }))
}

/// Export as HTML…: a standalone page with the picture embedded, in Downloads (writeEaselHTML); its path.
pub fn export_html(doc: &Easel, window: &Window) -> Result<PathBuf, String> {
    let png =
        embedded_png(doc, window).map_err(|_| "Bay couldn't write the HTML file.".to_owned())?;
    let page = html(doc, png.as_ref());
    let title: String = doc.title.chars().take(120).collect();
    let name = if title.is_empty() {
        "Easel".to_owned()
    } else {
        title
    };
    let path = crate::library::free_path(&downloads()?, &name, "html");
    std::fs::write(&path, page).map_err(|_| "Bay couldn't write the HTML file.".to_owned())?;
    Ok(path)
}

/// Copies images into the Library's folder as PNGs (EaselFiles.retain), leaving out those that can't be read.
pub fn retain(paths: &[String]) -> Vec<RetainedImage> {
    paths
        .iter()
        .filter_map(|path| {
            let path = path.strip_prefix("file://").map_or_else(
                || path.clone(),
                |p| bay_core::js::decode_uri_component(p).unwrap_or_else(|| p.to_owned()),
            );
            let (kept, width, height) = crate::library::retain_image(&path)?;
            Some(RetainedImage {
                path: kept,
                width: f64::from(width),
                height: f64::from(height),
            })
        })
        .collect()
}
