//! Lucide's bundled vectors under the saved SF Symbol identifiers. Mirrors symbols.web.tsx's aliases and fills.
//! Source and ISC attribution: assets/README.md and assets/LICENSE.lucide.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::{Arc, LazyLock};

use gpui::{DevicePixels, SvgRenderer, SvgSize, size};
use serde::Deserialize;

use super::SymbolPixels;

type Node = (String, BTreeMap<String, String>);

#[derive(Deserialize)]
struct Assets {
    symbols: BTreeMap<String, Vec<Node>>,
}

static ASSETS: LazyLock<Assets> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/lucide-symbols.json"))
        .expect("bundled Lucide vectors are valid JSON")
});

static RENDERER: LazyLock<SvgRenderer> = LazyLock::new(|| SvgRenderer::new(Arc::new(())));

fn symbol_name(name: &str) -> &str {
    match name {
        "arrow.up.forward" => "arrow.up.right",
        "arrow.triangle.pull" | "arrow.triangle.swap" => "arrow.triangle.2.circlepath",
        "square.stack.3d.up" => "square.stack",
        "macbook.and.iphone" => "laptopcomputer",
        "doc.plaintext" => "doc",
        "clear" => "xmark.square",
        "globe.americas" => "globe",
        "puzzlepiece" => "puzzlepiece.extension",
        "lock.open.trianglebadge.exclamationmark" => "lock.open",
        "circle.slash" => "nosign",
        "circle.dotted" => "circle.dashed",
        "doc.text.magnifyingglass" => "text.magnifyingglass",
        "magnifyingglass.circle" | "1.magnifyingglass" => "magnifyingglass",
        "plus.square" => "macwindow.badge.plus",
        "hifispeaker" | "hifispeaker.2" => "speaker.wave.2",
        "cable.connector" => "link",
        "questionmark" => "questionmark.circle",
        _ => {
            for (prefix, mapped) in [
                ("gobackward", "arrow.counterclockwise"),
                ("goforward", "arrow.clockwise"),
            ] {
                if name == prefix
                    || name.strip_prefix(prefix).is_some_and(|suffix| {
                        suffix.strip_prefix('.').is_some_and(|digits| {
                            !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())
                        })
                    })
                {
                    return mapped;
                }
            }
            name
        }
    }
}

enum Fill {
    Outline,
    Solid(&'static [usize]),
    Knockout(usize),
}

fn fill(name: &str, filled: bool) -> Fill {
    if name == "circle" {
        return Fill::Solid(&[]);
    }
    if !filled {
        return Fill::Outline;
    }
    match name {
        "arrow.down.circle"
        | "arrow.right.circle"
        | "arrow.uturn.backward.circle"
        | "checkmark.circle"
        | "checkmark.seal"
        | "dollarsign.circle"
        | "ellipsis.circle"
        | "equal.circle"
        | "exclamationmark.circle"
        | "exclamationmark.triangle"
        | "info.circle"
        | "minus.circle"
        | "person.crop.circle"
        | "questionmark.circle"
        | "stop.circle"
        | "xmark.circle"
        | "camera"
        | "creditcard"
        | "key"
        | "photo"
        | "tag"
        | "gearshape" => Fill::Knockout(0),
        "play.circle" | "house" | "tv" => Fill::Knockout(1),
        "terminal" => Fill::Knockout(2),
        "backward.end" | "speaker.slash" | "speaker.wave.2" | "speaker.wave.3" | "crown"
        | "leaf" | "lock" => Fill::Solid(&[0]),
        "forward.end" | "pin" => Fill::Solid(&[1]),
        "moon.stars" | "mic" => Fill::Solid(&[2]),
        "person.2" => Fill::Solid(&[0, 3]),
        "backward"
        | "bolt"
        | "bookmark"
        | "cloud"
        | "drop"
        | "flag"
        | "flame"
        | "folder"
        | "forward"
        | "heart"
        | "moon"
        | "pause"
        | "person"
        | "play"
        | "puzzlepiece.extension"
        | "shield"
        | "star"
        | "video" => Fill::Solid(&[]),
        _ => Fill::Outline,
    }
}

fn node(svg: &mut String, (tag, attributes): &Node, paint: &str) {
    // The generator's SVG nodes are bundled, not user input. Symbol names are used only as lookup keys.
    let _ = write!(svg, "<{tag}");
    for (name, value) in attributes {
        if (name == "fill" && paint.contains(" fill="))
            || (name == "stroke" && paint.contains(" stroke="))
        {
            continue;
        }
        let escaped = value
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;");
        let _ = write!(svg, " {name}=\"{escaped}\"");
    }
    let _ = write!(svg, "{paint}/>");
}

pub(super) fn draw(
    name: &str,
    points: f32,
    weight: u16,
    pixel_scale: f32,
    color: [f32; 4],
) -> Option<SymbolPixels> {
    let pixels = points * pixel_scale;
    // Bound allocation at this public entry, including NaNs and invalid sizes. UI icons are far below this limit.
    if !points.is_finite()
        || !pixel_scale.is_finite()
        || points <= 0.
        || pixel_scale <= 0.
        || !pixels.is_finite()
        || !(1. ..=4096.).contains(&pixels)
        || color.iter().any(|c| !c.is_finite())
    {
        return None;
    }
    let side = pixels.round() as i32;
    let base = name.strip_suffix(".fill").unwrap_or(name);
    let key = symbol_name(base);
    let nodes = ASSETS
        .symbols
        .get(key)
        .or_else(|| ASSETS.symbols.get("exclamationmark.circle"))?;
    let [r, g, b, a] = color.map(|c| c.clamp(0., 1.));
    let stroke = match weight {
        0..=300 => 1.6,
        301..=400 => 1.9,
        401..=500 => 2.1,
        501..=600 => 2.3,
        _ => 2.5,
    };
    let stroke = f32::max(stroke, 1.1 * 24. / pixels);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"{stroke}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" color=\"white\"><g>",
    );
    match fill(key, name.ends_with(".fill")) {
        Fill::Outline => {
            for part in nodes {
                node(&mut svg, part, "");
            }
        }
        Fill::Solid(indices) => {
            for (index, part) in nodes.iter().enumerate() {
                node(
                    &mut svg,
                    part,
                    if indices.is_empty() || indices.contains(&index) {
                        " fill=\"currentColor\""
                    } else {
                        ""
                    },
                );
            }
        }
        Fill::Knockout(solid) => {
            svg.push_str("<mask id=\"holes\" maskUnits=\"userSpaceOnUse\" x=\"-4\" y=\"-4\" width=\"32\" height=\"32\"><rect x=\"-4\" y=\"-4\" width=\"32\" height=\"32\" fill=\"white\" stroke=\"none\"/>");
            for (_, part) in nodes.iter().enumerate().filter(|(i, _)| *i != solid) {
                node(&mut svg, part, " fill=\"none\" stroke=\"black\"");
            }
            svg.push_str("</mask><g mask=\"url(#holes)\">");
            node(&mut svg, nodes.get(solid)?, " fill=\"currentColor\"");
            svg.push_str("</g>");
        }
    }
    svg.push_str("</g></svg>");
    let parsed = RENDERER.parse_svg(svg.as_bytes()).ok()?;
    let image = RENDERER
        .render_parsed(
            &parsed,
            SvgSize::ExactSize(size(DevicePixels(side), DevicePixels(side))),
        )
        .ok()?;
    // Rasterize coverage first, then apply one ink colour in straight alpha. This avoids quantization from
    // premultiplying translucent coloured strokes and unpremultiplying tiny edge alphas in the SVG renderer.
    let ink = [b, g, r].map(|c| (c * 255.).round() as u8);
    let mut bgra = image.as_bytes(0)?.to_owned();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        let alpha = (f32::from(pixel[3]) * a).round() as u8;
        if alpha == 0 {
            *pixel = [0; 4];
        } else {
            *pixel = [ink[0], ink[1], ink[2], alpha];
        }
    }
    Some(SymbolPixels {
        width: side as u32,
        height: side as u32,
        bgra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_icon(name: &str, weight: u16, color: [f32; 4]) -> SymbolPixels {
        draw(name, 16., weight, 2., color).expect("bundled icon draws")
    }

    fn ink(symbol: &SymbolPixels) -> u32 {
        symbol
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from(p[3]))
            .sum()
    }

    #[test]
    fn every_bundled_vector_rasterizes() {
        assert!(ASSETS.symbols.keys().all(|name| {
            ink(&draw_icon(name, 400, [1.; 4])) > 0
                && ink(&draw_icon(&format!("{name}.fill"), 400, [1.; 4])) > 0
        }));
    }

    #[test]
    fn aliases_and_unmapped_saved_names_keep_visible_icons() {
        for (name, expected) in [
            ("arrow.up.forward", "arrow.up.right"),
            ("gobackward.15", "arrow.counterclockwise"),
            ("globe.fill", "globe"),
            ("unknown.user.symbol", "exclamationmark.circle"),
        ] {
            assert_eq!(
                draw_icon(name, 400, [1.; 4]),
                draw_icon(expected, 400, [1.; 4])
            );
        }
    }

    #[test]
    fn icons_are_straight_alpha_bgra_at_requested_size_and_color() {
        let icon = draw_icon("globe", 400, [1., 0., 0., 0.25]);
        assert_eq!(
            (icon.width, icon.height, icon.bgra.len()),
            (32, 32, 32 * 32 * 4)
        );
        assert!(icon.bgra.as_chunks::<4>().0.iter().any(|p| p[3] == 64));
        assert!(
            icon.bgra
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 0)
                .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 255)
        );
    }

    #[test]
    fn filled_badges_cut_transparent_holes() {
        let filled = draw_icon("checkmark.circle.fill", 400, [1.; 4]);
        assert!(ink(&filled) > ink(&draw_icon("checkmark.circle", 400, [1.; 4])));
        let badge = draw_icon("exclamationmark.circle.fill", 400, [1.; 4]);
        assert_eq!(
            badge.bgra[(13 * 32 + 16) * 4 + 3],
            0,
            "the mark cuts through the disc"
        );
        assert_eq!(
            badge.bgra[(16 * 32 + 10) * 4 + 3],
            255,
            "the surrounding disc is opaque"
        );
    }

    #[test]
    fn heavier_weights_cover_more_pixels() {
        assert!(ink(&draw_icon("xmark", 700, [1.; 4])) > ink(&draw_icon("xmark", 300, [1.; 4])));
    }

    #[test]
    fn critical_ui_symbols_resolve_without_warning_fallback() {
        let warning = draw_icon("exclamationmark.circle", 400, [1.; 4]);
        let critical = [
            // Window controls
            "window.minimize",
            "window.maximize",
            "window.restore",
            "window.close",
            // Sidebar
            "sidebar.left",
            "sidebar.right",
            "plus",
            "folder",
            "folder.badge.plus",
            "pin",
            "pin.slash",
            "circle.dotted",
            "ellipsis",
            "ellipsis.circle",
            "rectangle.stack",
            "macwindow",
            "macwindow.badge.plus",
            "square.on.square",
            "square.stack",
            "line.3.horizontal",
            // Toolbar & command bar
            "chevron.left",
            "chevron.right",
            "arrow.clockwise",
            "arrow.counterclockwise",
            "lock",
            "lock.open",
            "lock.open.trianglebadge.exclamationmark",
            "magnifyingglass",
            "magnifyingglass.circle",
            "doc.text.magnifyingglass",
            "1.magnifyingglass",
            "plus.magnifyingglass",
            "minus.magnifyingglass",
            "plus.square",
            "link",
            "slider.horizontal.3",
            "square.and.arrow.up",
            "translate",
            "star",
            "bookmark",
            // Settings
            "gearshape",
            "paintpalette",
            "shield",
            "key",
            "keyboard",
            "puzzlepiece.extension",
            "macbook.and.iphone",
            "calendar",
            "bell",
            "externaldrive",
            "person.crop.circle",
            "info.circle",
            // Library
            "books.vertical",
            "clock",
            "arrow.down.circle",
            "photo",
            "doc.text",
            "archivebox",
            "trash",
            // Media & cast
            "play",
            "pause",
            "forward",
            "backward",
            "forward.end",
            "backward.end",
            "speaker.wave.2",
            "speaker.wave.3",
            "speaker.slash",
            "pip.enter",
            "pip.exit",
            "tv",
            "tv.and.mediabox",
            "hifispeaker",
            "hifispeaker.2",
            "gobackward.15",
            "goforward.15",
            // Boosts
            "paintbrush",
            "wand.and.stars",
            "sparkles",
            "scope",
            "textformat",
            "dice",
            "curlybraces",
            "arrow.uturn.backward",
            "arrow.uturn.forward",
            // Downloads
            "arrow.down.doc",
            "square.and.arrow.down",
            "finder",
            "xmark.circle",
            "checkmark.circle",
            "stop.circle",
            // Sync
            "arrow.triangle.2.circlepath",
            "arrow.triangle.pull",
            "arrow.triangle.swap",
            "exclamationmark.icloud",
            "doc.on.doc",
            "doc.plaintext",
            "laptopcomputer",
            "iphone",
            // Extensions
            "puzzlepiece",
            "hammer",
            "wrench.and.screwdriver",
            "terminal",
            // Prompts & import
            "questionmark",
            "questionmark.circle",
            "cable.connector",
            "dot.radiowaves.left.and.right",
            "camera",
            "mic",
            "location",
            "exclamationmark.triangle",
            "hand.raised",
        ];
        for name in critical {
            let base = name.strip_suffix(".fill").unwrap_or(name);
            let resolved = symbol_name(base);
            assert!(
                ASSETS.symbols.contains_key(resolved),
                "critical UI symbol {name:?} (resolved {resolved:?}) is unmapped in lucide-symbols.json"
            );
            assert_ne!(
                resolved, "exclamationmark.circle",
                "critical UI symbol {name:?} must not resolve to the warning fallback"
            );
            let drawn = draw_icon(name, 400, [1.; 4]);
            assert!(ink(&drawn) > 0, "critical UI symbol {name:?} drew blank");
            assert_ne!(
                drawn, warning,
                "critical UI symbol {name:?} unexpectedly rendered as the warning icon"
            );
        }
        // An arbitrary saved SF Symbol name still renders the warning fallback without losing its identifier.
        for unmapped in ["unknown.user.symbol", "custom.saved.sf.symbol"] {
            assert!(!ASSETS.symbols.contains_key(symbol_name(unmapped)));
            assert_eq!(draw_icon(unmapped, 400, [1.; 4]), warning);
        }
    }

    #[test]
    fn lucide_attribution_is_preserved() {
        assert!(crate::LUCIDE_LICENSE.contains("ISC License"));
        assert!(crate::LUCIDE_LICENSE.contains("Lucide Icons and Contributors"));
        assert!(crate::LUCIDE_LICENSE.contains("Feather"));
    }

    #[test]
    fn invalid_dimensions_do_not_allocate() {
        for (points, scale) in [
            (0., 2.),
            (-1., 2.),
            (f32::NAN, 2.),
            (16., f32::INFINITY),
            (4097., 1.),
        ] {
            assert!(draw("globe", points, 400, scale, [1.; 4]).is_none());
        }
    }
}
