//! An Easel leaving the app (EaselFiles.exportHTML and EaselSharing.snapshot in ios/Easel.swift, easelShare.ts): the
//! picture as SVG for the app to render to PNG, the standalone HTML page, and the snapshot a shared page shows. Only
//! the picture and the explicit web links leave: no local paths, profiles or live sessions.

use std::collections::HashSet;
use std::fmt::Write as _;

use serde_json::json;

use super::draw::{DrawOp, Measure, draw_item};
use super::geometry::{Rect, bounded_scale, content_bounds, safe_url};
use crate::library::doc::Easel;

/// The picture: SVG `width` × `height` pixels showing `bounds` of the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub svg: String,
    pub width: u32,
    pub height: u32,
    pub bounds: Rect,
}

/// The rendered picture a share or an HTML page carries: a PNG as base64, and its size.
#[derive(Clone, Debug, PartialEq)]
pub struct Png {
    pub base64: String,
    pub width: u32,
    pub height: u32,
}

/// Text made safe for HTML and XML (escaped).
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn n(v: f64) -> String {
    let rounded = (v * 1000.).round() / 1000.;
    if rounded == 0. {
        "0".into()
    } else {
        format!("{rounded}")
    }
}

/// The font the canvas and its export write in.
pub const FONT_FAMILY: &str = "Helvetica Neue, Helvetica, Arial, sans-serif";

/// Every item on its background, within what a canvas can hold (renderEasel); none when there's nothing to draw.
pub fn picture(
    doc: &Easel,
    image_shown: &dyn Fn(&str) -> bool,
    measure: Measure,
) -> Option<Picture> {
    let bounds = content_bounds(&doc.items).filter(|b| b.width > 0. && b.height > 0.)?;
    let scale = bounded_scale(bounds.width, bounds.height);
    // Both sides are bounded to 16384 by the scale, so they fit.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (width, height) = (
        (bounds.width * scale).ceil().max(1.) as u32,
        (bounds.height * scale).ceil().max(1.) as u32,
    );
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{} {} {} {}">"#,
        n(bounds.x),
        n(bounds.y),
        n(bounds.width),
        n(bounds.height)
    );
    let _ = write!(
        svg,
        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
        n(bounds.x),
        n(bounds.y),
        n(bounds.width),
        n(bounds.height),
        escaped(&doc.background)
    );
    let mut clips = 0;
    for item in &doc.items {
        for op in draw_item(item, image_shown, measure) {
            write_op(&mut svg, &op, &mut clips);
        }
    }
    svg.push_str("</svg>");
    Some(Picture {
        svg,
        width,
        height,
        bounds,
    })
}

fn write_op(svg: &mut String, op: &DrawOp, clips: &mut usize) {
    let stroke = |color: &str, width: f64| {
        format!(
            r#"fill="none" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round""#,
            escaped(color),
            n(width)
        )
    };
    let _ = match op {
        DrawOp::Fill { rect, color, alpha } => write!(
            svg,
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}" fill-opacity="{}"/>"#,
            n(rect.x),
            n(rect.y),
            n(rect.width),
            n(rect.height),
            escaped(color),
            n(*alpha)
        ),
        DrawOp::StrokeRect { rect, color, width } => write!(
            svg,
            r#"<rect x="{}" y="{}" width="{}" height="{}" {}/>"#,
            n(rect.x),
            n(rect.y),
            n(rect.width),
            n(rect.height),
            stroke(color, *width)
        ),
        DrawOp::Ellipse {
            center,
            radii,
            color,
            width,
        } => write!(
            svg,
            r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" {}/>"#,
            n(center.x),
            n(center.y),
            n(radii.x),
            n(radii.y),
            stroke(color, *width)
        ),
        DrawOp::Stroke {
            points,
            color,
            width,
        } => {
            let list: Vec<String> = points
                .iter()
                .map(|p| format!("{},{}", n(p.x), n(p.y)))
                .collect();
            write!(
                svg,
                r#"<polyline points="{}" {}/>"#,
                list.join(" "),
                stroke(color, *width)
            )
        }
        DrawOp::Text {
            at,
            text,
            size,
            color,
        } => write!(
            svg,
            r#"<text x="{}" y="{}" font-size="{}" font-family="{FONT_FAMILY}" fill="{}" dominant-baseline="text-before-edge" xml:space="preserve">{}</text>"#,
            n(at.x),
            n(at.y),
            n(*size),
            escaped(color),
            escaped(text)
        ),
        DrawOp::Image { path, rect } => write!(
            svg,
            r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" href="{}"/>"#,
            n(rect.x),
            n(rect.y),
            n(rect.width),
            n(rect.height),
            escaped(path)
        ),
        DrawOp::Clip(rect) => {
            *clips += 1;
            write!(
                svg,
                r#"<clipPath id="c{clips}"><rect x="{}" y="{}" width="{}" height="{}"/></clipPath><g clip-path="url(#c{clips})">"#,
                n(rect.x),
                n(rect.y),
                n(rect.width),
                n(rect.height)
            )
        }
        DrawOp::Unclip => write!(svg, "</g>"),
    };
}

/// The items' web links, each once, titled by their source or text (the share snapshot's links).
fn source_links(doc: &Easel, unique: bool) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    doc.items
        .iter()
        .filter_map(|item| {
            let value = item
                .source
                .as_ref()
                .map(|s| s.url.as_str())
                .or(item.url.as_deref())
                .unwrap_or_default();
            let url = safe_url(value)?;
            if unique && !seen.insert(url.clone()) {
                return None;
            }
            let title = item
                .source
                .as_ref()
                .map(|s| s.title.clone())
                .or_else(|| item.text.clone())
                .unwrap_or_else(|| url.clone());
            Some((url, title))
        })
        .collect()
}

/// The standalone page Export as HTML… saves (exportHTML): the title, the picture embedded, and the sources.
pub fn html(doc: &Easel, png: Option<&Png>) -> String {
    let title = if doc.title.is_empty() {
        "Easel"
    } else {
        &doc.title
    };
    let picture = match png {
        Some(png) => format!(
            r#"<img alt="{}" width="{}" height="{}" src="data:image/png;base64,{}">"#,
            escaped(title),
            png.width,
            png.height,
            png.base64
        ),
        None => "<p>Empty canvas</p>".into(),
    };
    let links: String = source_links(doc, false)
        .iter()
        .map(|(url, label)| {
            format!(
                r#"<li><a href="{}" rel="noreferrer noopener">{}</a></li>"#,
                escaped(url),
                escaped(label)
            )
        })
        .collect();
    let sources = if links.is_empty() {
        String::new()
    } else {
        format!("<h2>Sources</h2><ul>{links}</ul>")
    };
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>{t}</title><style>body{{margin:32px;font:16px system-ui,sans-serif;color:#202124;background:#fafafa}}h1{{font-size:24px}}img{{max-width:100%;height:auto;border:1px solid #ddd}}a{{color:#165dce}}li{{margin:8px 0}}</style>
<h1>{t}</h1>{picture}{sources}</html>"#,
        t = escaped(title)
    )
}

/// What a shared Easel's page shows (easelShareSnapshot): only the rendered picture and its unique safe links.
pub fn share_snapshot(doc: &Easel, title: &str, png: Option<&Png>) -> Result<String, String> {
    if !doc.items.is_empty() && png.is_none() {
        return Err("Couldn’t render this Easel. Try again.".into());
    }
    let links: Vec<_> = source_links(doc, true)
        .into_iter()
        .map(|(url, title)| json!({ "url": url, "title": title }))
        .collect();
    let image = png.map(|p| {
        json!({
            "data": format!("data:image/png;base64,{}", p.base64),
            "width": p.width,
            "height": p.height,
        })
    });
    let snapshot = json!({
        "version": 1,
        "title": if title.is_empty() { "Untitled Easel" } else { title },
        "background": if doc.background.is_empty() { "#FFFFFF" } else { &doc.background },
        "image": image,
        "links": links,
    })
    .to_string();
    enforce_share_limit(snapshot, SHARE_MAX_BYTES)
}

const SHARE_MAX_BYTES: usize = 16 * 1024 * 1024;

fn enforce_share_limit(snapshot: String, limit: usize) -> Result<String, String> {
    if snapshot.len() > limit {
        return Err("This Easel is too large to share. Export it as HTML instead.".into());
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::doc::{CaptureSource, EaselItem};
    use serde_json::Value;

    fn document(items: Vec<EaselItem>) -> Easel {
        Easel {
            id: "private-document-id".into(),
            title: "Private title".into(),
            background: "#123456".into(),
            items,
            created_at: 1.0.into(),
            updated_at: 2.0.into(),
            space_id: "private-profile".into(),
            native_edit_id: None,
        }
    }

    fn item(kind: &str) -> EaselItem {
        serde_json::from_value(
            json!({ "id": format!("i-{kind}"), "kind": kind, "x": 0, "y": 0, "width": 10, "height": 10 }),
        )
        .unwrap()
    }

    fn source(url: &str, title: &str) -> Option<CaptureSource> {
        Some(CaptureSource {
            url: url.into(),
            title: title.into(),
            clip: None,
            viewport_width: None,
            viewport_height: None,
            profile_id: Some("secret".into()),
        })
    }

    fn png() -> Png {
        Png {
            base64: "cG5n".into(),
            width: 100,
            height: 50,
        }
    }

    #[test]
    fn a_shared_snapshot_includes_only_the_picture_and_unique_safe_source_links() {
        let mut image = item("image");
        image.path = Some("/private/library/image.png".into());
        image.source = source("https://example.test", "Source");
        image.extra.insert("live".into(), Value::Bool(true));
        let mut duplicate = item("link");
        duplicate.url = Some("https://example.test/".into());
        duplicate.text = Some("Duplicate".into());
        let mut unsafe_link = item("link");
        unsafe_link.url = Some("javascript:alert(1)".into());
        let mut local = item("image");
        local.source = source("file:///private/local.png", "");
        let doc = document(vec![image, duplicate, unsafe_link, local]);
        let text = share_snapshot(&doc, "Public title", Some(&png())).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({
                "version": 1,
                "title": "Public title",
                "background": "#123456",
                "image": { "data": "data:image/png;base64,cG5n", "width": 100, "height": 50 },
                "links": [{ "url": "https://example.test/", "title": "Source" }],
            })
        );
        for private in [
            "private",
            "live",
            "path",
            "profileId",
            "createdAt",
            "updatedAt",
        ] {
            assert!(!text.contains(private), "{private}");
        }
    }

    #[test]
    fn empty_canvases_share_without_an_image_and_populated_ones_must_render() {
        let empty: Value =
            serde_json::from_str(&share_snapshot(&document(vec![]), "", None).unwrap()).unwrap();
        assert_eq!(empty["image"], Value::Null);
        assert_eq!(empty["title"], "Untitled Easel");
        assert!(
            share_snapshot(&document(vec![item("rect")]), "", None)
                .unwrap_err()
                .contains("render")
        );
    }

    #[test]
    fn encoded_sharing_payloads_enforce_the_servers_byte_limit() {
        // Multi-byte UTF-8: 600 chars × 2 bytes = 1200 bytes > 1024-byte cap.
        let snapshot = share_snapshot(&document(vec![]), &"é".repeat(600), None).unwrap();
        assert!(snapshot.len() > 1024);
        assert!(
            enforce_share_limit(snapshot, 1024)
                .unwrap_err()
                .contains("too large")
        );
    }

    #[test]
    fn html_export_embeds_the_canvas_escapes_labels_and_never_exports_local_paths() {
        let mut a = item("rect");
        a.source = source("https://example.test/?a=1&b=2", r#"<Source "label">"#);
        let mut b = item("rect");
        b.source = source("file:///private/secret", "");
        let mut doc = document(vec![a, b]);
        doc.title = "<Test>".into();
        let page = html(&doc, Some(&png()));
        assert!(page.contains("data:image/png;base64,cG5n"));
        assert!(page.contains("&lt;Test&gt;"));
        assert!(page.contains("&lt;Source &quot;label&quot;&gt;"));
        assert!(page.contains("a=1&amp;b=2"));
        assert!(page.contains("Content-Security-Policy"));
        assert!(!page.contains("/private/"));
        assert!(!page.contains("profileId"));
        assert!(html(&document(vec![]), None).contains("<p>Empty canvas</p>"));
    }

    #[test]
    fn the_picture_covers_every_item_and_escapes_what_it_writes() {
        let mut note = item("text");
        note.text = Some("<b>&".into());
        note.width = 200.0.into();
        let mut image = item("image");
        image.path = Some("/m/a \"b\".png".into());
        let doc = document(vec![note, image]);
        let shown = picture(&doc, &|_| true, &|t, _| t.len() as f64 * 10.).unwrap();
        assert_eq!(shown.bounds, Rect::new(-4., -4., 208., 18.));
        assert_eq!((shown.width, shown.height), (208, 18));
        assert!(shown.svg.contains("&lt;b&gt;&amp;"));
        assert!(shown.svg.contains(r#"href="/m/a &quot;b&quot;.png""#));
        assert!(shown.svg.contains(r##"fill="#123456""##));
        assert!(picture(&document(vec![]), &|_| true, &|_, _| 0.).is_none());
    }
}
