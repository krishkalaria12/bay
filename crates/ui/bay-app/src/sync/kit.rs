//! The recovery kit (SyncModule.swift's Recovery Kit functions): its words, its QR code, the PDF and its preview (drawn
//! by the Swift library's `syncKit` services), saving and copying it. Copies go through `site::copy_text`, which a
//! check sends to BAY_DEV_CLIPBOARD's file.

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;
use gpui::{App, Image, ImageFormat};
use serde_json::json;
use zeroize::Zeroizing;

use super::{handle, when};
use crate::platform::services::{self, Verb};

/// The kit's date, as the Mac's long style writes it ("December 4, 2026").
fn today() -> String {
    chrono::Local::now().format("%B %-d, %Y").to_string()
}

fn device() -> String {
    bay_sync_engine::computer_name()
}

/// The QR code's modules for the chain's key, as "0" and "1" row by row, and its side.
fn modules(entropy: &[u8; 32]) -> (usize, Zeroizing<String>) {
    let (side, modules) = bay_sync::phrase_qr(entropy);
    let text: String = modules
        .iter()
        .map(|m| if *m != 0 { '1' } else { '0' })
        .collect();
    (side, Zeroizing::new(text))
}

/// The QR code as a PNG, `scale` pixels a module with a one-module margin, for the Connect sheet.
pub fn qr_image(entropy: &[u8; 32], scale: u32) -> Option<Arc<Image>> {
    let (side, modules) = bay_sync::phrase_qr(entropy);
    let width = (side as u32 + 2) * scale;
    let mut picture = image::GrayImage::from_pixel(width, width, image::Luma([255]));
    for y in 0..side {
        for x in 0..side {
            if modules[y * side + x] == 0 {
                continue;
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    let (px, py) = ((x as u32 + 1) * scale + dx, (y as u32 + 1) * scale + dy);
                    picture.put_pixel(px, py, image::Luma([0]));
                }
            }
        }
    }
    let mut png = Vec::new();
    picture
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

/// The kit's PDF, drawn by Swift.
fn pdf(words: &[String], entropy: &[u8; 32]) -> Option<Vec<u8>> {
    let (side, modules) = modules(entropy);
    let args = json!({ "words": words, "device": device(), "side": side, "modules": &*modules });
    let answer = services::ask(Verb::SyncKitPdf, &args);
    base64::engine::general_purpose::STANDARD
        .decode(answer.as_str()?)
        .ok()
}

/// The kit's page as a picture `width` points wide.
pub fn preview(words: &[String], entropy: &[u8; 32], width: f32) -> Option<Arc<Image>> {
    let (side, modules) = modules(entropy);
    let args = json!({ "words": words, "device": device(), "side": side, "modules": &*modules, "width": width, "scale": 2 });
    let answer = services::ask(Verb::SyncKitPreview, &args);
    let png = base64::engine::general_purpose::STANDARD
        .decode(answer.as_str()?)
        .ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

/// The kit as text or PDF.
fn kit(words: &[String], entropy: &[u8; 32], text: bool) -> Option<Vec<u8>> {
    if text {
        Some(bay_sync_engine::ui::kit_text(words, &today(), &device()).into_bytes())
    } else {
        pdf(words, entropy)
    }
}

/// Writes the kit to `path`: whole, or not at all. False when it couldn't be made or written.
fn write(words: &[String], entropy: &[u8; 32], text: bool, path: &std::path::Path) -> bool {
    kit(words, entropy, text)
        .is_some_and(|bytes| bay_core::disk::replace_file(path, &bytes).is_ok())
}

/// With the words and key, once sync gives them.
fn with_key(cx: &mut App, then: impl FnOnce(Vec<String>, [u8; 32], &mut App) + 'static) {
    let Some(handle) = handle() else {
        return;
    };
    let entropy = handle.entropy();
    when(handle.recovery_words(), cx, move |words, cx| {
        when(entropy, cx, move |entropy, cx| {
            if let (Some(words), Some(entropy)) = (words, entropy) {
                then(words, entropy, cx);
            }
        });
    });
}

/// Writes the kit to `path` (a check's, or the one the save panel chose); `done` hears where, or None.
#[cfg(feature = "harness")]
pub fn save_to(path: PathBuf, text: bool, cx: &mut App) {
    with_key(cx, move |words, entropy, _| {
        let written = write(&words, &entropy, text, &path);
        super::remember(json!({ "saveKit": written.then(|| path.to_string_lossy().into_owned()) }));
    });
}

/// Asks where to save the kit (a save panel), then saves it; `done` hears the path, or None when it wasn't saved.
pub fn save(text: bool, cx: &mut App, done: impl FnOnce(Option<String>, &mut App) + 'static) {
    let name = if text {
        "Bay Recovery Kit.txt"
    } else {
        "Bay Recovery Kit.pdf"
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&home.join("Documents"), Some(name));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = chosen.await else {
            return;
        };
        cx.update(|cx| {
            with_key(cx, move |words, entropy, cx| {
                let written = write(&words, &entropy, text, &path);
                done(written.then(|| path.to_string_lossy().into_owned()), cx);
            });
        });
    })
    .detach();
}

/// Copies the 24 words.
pub fn copy_words(cx: &mut App) {
    with_key(cx, |words, _, cx| {
        crate::site::copy_text(&words.join(" "), cx)
    });
}

/// Copies the kit as text.
pub fn copy_kit(cx: &mut App) {
    with_key(cx, |words, _, cx| {
        let text = bay_sync_engine::ui::kit_text(&words, &today(), &device());
        crate::site::copy_text(&text, cx);
    });
}

/// Shares the kit's PDF through the same native sheet as a capture.
#[cfg(target_os = "macos")]
pub fn share_kit(cx: &mut App) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    with_key(cx, |words, entropy, _| {
        let Some(bytes) = pdf(&words, &entropy) else {
            return;
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "bay-recovery-kit-{}-{stamp}.pdf",
            std::process::id()
        ));
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            if file.write_all(&bytes).is_ok() {
                bay_parts::share::share_file(
                    &path.to_string_lossy(),
                    "Bay Recovery Kit",
                    None,
                    "settings",
                );
            }
            let _ = std::fs::remove_file(path);
        }
    });
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn share_kit(_cx: &mut App) {
    eprintln!("bay: sharing a recovery kit PDF is unavailable on this desktop");
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_kit_that_cant_be_written_says_so_and_leaves_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Bay Recovery Kit.txt");
        std::fs::write(&path, "the last kit").unwrap();
        let words = vec!["abandon".to_owned(); 24];
        let allow = |mode| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).unwrap()
        };
        allow(0o500);
        assert!(!write(&words, &[0; 32], true, &path));
        allow(0o700);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the last kit");
        assert!(write(&words, &[0; 32], true, &path));
        assert!(std::fs::read_to_string(&path).unwrap().contains("abandon"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
