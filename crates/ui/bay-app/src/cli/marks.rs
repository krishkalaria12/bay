//! Who controls Bay, as a badge: a known coding agent's mark, another app's own icon, or a terminal.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bay_runtime::control::CallerInfo;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, Image, ImageFormat, div, img, prelude::*, px};

/// An agent's mark (marks/README.md) and the colour it's known by; black turns white on a dark theme.
struct Mark {
    svg: &'static str,
    tile: &'static str,
}

const BLACK: &str = "#111111";
const WHITE: &str = "#FFFFFF";

fn mark(name: &str) -> Option<Mark> {
    let (svg, tile) = match name {
        "Claude Code" => (include_str!("marks/claude.svg"), "#D97757"),
        "Codex" => (include_str!("marks/codex.svg"), BLACK),
        "Cursor" | "Cursor Agent" => (include_str!("marks/cursor.svg"), BLACK),
        "Gemini CLI" => (include_str!("marks/gemini.svg"), "#4285F4"),
        "Copilot CLI" => (include_str!("marks/copilot.svg"), BLACK),
        "OpenCode" => (include_str!("marks/opencode.svg"), BLACK),
        "Qwen Code" => (include_str!("marks/qwen.svg"), "#605CEC"),
        "Cline" => (include_str!("marks/cline.svg"), BLACK),
        "Amp" => (include_str!("marks/amp.svg"), "#F34E3F"),
        _ => return None,
    };
    Some(Mark { svg, tile })
}

thread_local! {
    /// Marks by name and ink, so GPUI draws each once.
    static MARKS: RefCell<HashMap<(String, &'static str), Arc<Image>>> = RefCell::default();
}

fn inked(name: &str, svg: &str, ink: &'static str) -> Arc<Image> {
    MARKS.with_borrow_mut(|marks| {
        marks
            .entry((name.to_owned(), ink))
            .or_insert_with(|| {
                let svg = svg.replacen("<path ", &format!("<path fill=\"{ink}\" "), 1);
                Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
            })
            .clone()
    })
}

/// The caller's badge, `size` points wide.
pub fn badge(caller: Option<&CallerInfo>, size: f32, theme: &Theme, cx: &gpui::App) -> AnyElement {
    let tile = |fill: &str| {
        div()
            .size(px(size))
            .rounded(px(size * 0.3))
            .flex()
            .items_center()
            .justify_center()
            .bg(color(fill))
    };
    if let Some(caller) = caller {
        if let Some(mark) = mark(&caller.name) {
            let (fill, ink) = match (mark.tile, theme.dark) {
                (BLACK, true) => (WHITE, BLACK),
                (fill, _) => (fill, WHITE),
            };
            return tile(fill)
                .child(img(inked(&caller.name, mark.svg, ink)).size(px(size * 0.64)))
                .into_any_element();
        }
        if let Some(icon) = caller
            .app
            .as_deref()
            .and_then(|path| bay_parts::downloads::file_icon_image(path, cx))
        {
            return img(icon).size(px(size)).into_any_element();
        }
    }
    tile(&theme.accent)
        .child(Icon::new("terminal").size(size * 0.55).color(color(WHITE)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mark_can_be_inked() {
        for name in [
            "Claude Code",
            "Codex",
            "Cursor",
            "Gemini CLI",
            "Copilot CLI",
            "OpenCode",
            "Qwen Code",
            "Cline",
            "Amp",
        ] {
            let mark = mark(name).expect(name);
            assert_eq!(mark.svg.matches("<path ").count(), 1, "{name}");
            let image = inked(name, mark.svg, WHITE);
            let svg = String::from_utf8(image.bytes().to_vec()).unwrap();
            assert!(svg.contains("<path fill=\"#FFFFFF\" d="), "{name}");
        }
        assert!(mark("Aider").is_none());
    }
}
