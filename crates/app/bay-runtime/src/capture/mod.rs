//! Capture, as Arc's: a selection put into the page picks a block or an area, the
//! engine takes its picture, and the picture shows over the page with its actions (copy, Library, Easel, Downloads,
//! Mark Up, Retake). Capture Full Page saves the whole page to Downloads; Capture in Portrait frames the page on its
//! space's colours. Quote cards put selected text on a card image.
//!
//! This module holds the decisions: where a capture shows and its bar (regionGeometry.ts), its file name, the
//! capture's job state (service.ts), the selection's script (captureScript.ts), Portrait's frame, quote cards and their
//! text-fragment links, and Mark Up's marks. The app runs the engine and the Mac.

pub mod fragment;
pub mod markup;
pub mod portrait;
pub mod quote;
pub mod script;
pub mod session;

use chrono::{Datelike, NaiveDateTime, Timelike};

/// Standard padded Base64 for images embedded in Easels or sent to the desktop clipboard.
pub fn image_base64(bytes: &[u8]) -> String {
    base64_simd::STANDARD.encode_to_string(bytes)
}

/// Metadata retained with a Library capture. Clip coordinates prefer the document origin over the viewport.
pub fn library_source(
    url: &str,
    title: &str,
    profile: &str,
    area: Option<&session::CaptureArea>,
) -> Option<crate::library::doc::CaptureSource> {
    crate::library::doc::web_link(url).then(|| crate::library::doc::CaptureSource {
        url: url.to_owned(),
        title: title.to_owned(),
        clip: area.map(|a| {
            [
                a.x.unwrap_or(a.left),
                a.y.unwrap_or(a.top),
                a.width,
                a.height,
            ]
            .into_iter()
            .map(Into::into)
            .collect()
        }),
        viewport_width: area.map(|a| a.viewport_width.into()),
        viewport_height: area.map(|a| a.viewport_height.into()),
        profile_id: Some(profile.to_owned()),
    })
}

/// The space kept round a capture over its page, and its bar of actions (constants.ts).
pub const CAPTURE_MARGIN: f64 = 16.;
pub const CAPTURE_BAR_HEIGHT: f64 = 40.;
pub const CAPTURE_BAR_GAP: f64 = 10.;
/// Below this pane width the bar's buttons drop their titles; below the second, the picture's size goes.
pub const COMPACT_BAR_BELOW: f64 = 740.;
pub const SIZE_HIDDEN_BELOW: f64 = 480.;

/// A rectangle in points from the pane's top-left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where a capture shows over its page, and its bar (CapturePlacement).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub image: Frame,
    pub bar_top: f64,
    pub bar_above: bool,
}

/// `Math.max(min, Math.min(max, v))`: `min` wins when the range is empty.
fn clamp(v: f64, min: f64, max: f64) -> f64 {
    min.max(max.min(v))
}

/// Where a capture shows (placeCapture): lifted from where it was taken (`from`, in the pane's points), kept inside the
/// pane with room for the bar below it (else above), and scaled down about its centre only when it can't fit.
pub fn place_capture(from: Frame, pane: (f64, f64)) -> Placement {
    let (pane_width, pane_height) = pane;
    let room = CAPTURE_BAR_HEIGHT + CAPTURE_BAR_GAP;
    let max_width = 40_f64.max(pane_width - CAPTURE_MARGIN * 2.);
    let max_height = 40_f64.max(pane_height - CAPTURE_MARGIN * 2. - room);
    let scale = 1_f64
        .min(max_width / from.width.max(1.))
        .min(max_height / from.height.max(1.));
    let (width, height) = (from.width * scale, from.height * scale);
    let x = clamp(
        from.x + (from.width - width) / 2.,
        CAPTURE_MARGIN,
        pane_width - CAPTURE_MARGIN - width,
    );
    let mut y = from.y + (from.height - height) / 2.;
    let below = y + height + room <= pane_height - CAPTURE_MARGIN;
    let above = y - room >= CAPTURE_MARGIN;
    if !below && above {
        y = clamp(
            y,
            CAPTURE_MARGIN + room,
            pane_height - CAPTURE_MARGIN - height,
        );
        return Placement {
            image: Frame {
                x,
                y,
                width,
                height,
            },
            bar_top: y - room,
            bar_above: true,
        };
    }
    y = clamp(
        y,
        CAPTURE_MARGIN,
        pane_height - CAPTURE_MARGIN - room - height,
    );
    Placement {
        image: Frame {
            x,
            y,
            width,
            height,
        },
        bar_top: y + height + CAPTURE_BAR_GAP,
        bar_above: false,
    }
}

/// Where the capture was on the page, in the pane's points (CaptureLayer's sourceBox); the whole pane for a capture of
/// what it shows. A marked-up capture keeps its size; its aspect is the image's.
pub fn source_box(
    area: Option<&session::CaptureArea>,
    image: &session::CapturedImage,
    pane: (f64, f64),
) -> Frame {
    let Some(area) = area else {
        return Frame {
            x: 0.,
            y: 0.,
            width: pane.0,
            height: pane.1,
        };
    };
    let k = pane.0 / area.viewport_width;
    Frame {
        x: area.left * k,
        y: area.top * k,
        width: area.width * k,
        height: area.width * k * image.height / image.width.max(1.),
    }
}

/// The bar's left edge: centred under the picture, kept 8 points inside the pane.
pub fn bar_left(image: Frame, bar_width: f64, pane_width: f64) -> f64 {
    let center = image.x + image.width / 2.;
    8_f64.max((pane_width - bar_width - 8.).min(center - bar_width / 2.))
}

/// What kind of capture a name is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureKind {
    Area,
    FullPage,
    Portrait,
}

/// The host of an address, with its port (URL.host); empty when it isn't one.
pub fn url_host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            let host = u.host_str()?.to_owned();
            Some(match u.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_default()
}

/// A capture's file name (captureName): the page's title (else its host) and when, as macOS names screenshots.
pub fn capture_name(title: &str, url: &str, at: NaiveDateTime, kind: CaptureKind) -> String {
    let host = url_host(url);
    let source = [title, host.as_str()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("Capture");
    let cleaned: String = source
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = collapsed.chars().take(60).collect();
    let base = match cut.trim() {
        "" => "Capture",
        b => b,
    };
    let label = match kind {
        CaptureKind::Area => "",
        CaptureKind::FullPage => " (Full Page)",
        CaptureKind::Portrait => " (Portrait)",
    };
    format!(
        "{base}{label} {:04}-{:02}-{:02} at {:02}.{:02}.{:02}",
        at.year(),
        at.month(),
        at.day(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

/// The time on this Mac's clock now, as a capture's name says it.
pub fn local_now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

/// The page an address shows, without its fragment: a capture is of one document.
pub fn page_key(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_encoding_matches_standard_base64_for_all_tails() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let data: Vec<_> = (0..=255u8).cycle().take(65_539).collect();
        for len in (0..=256).chain(65_534..=65_538) {
            let bytes = &data[1..][..len];
            assert_eq!(image_base64(bytes), STANDARD.encode(bytes), "length {len}");
        }
    }

    #[test]
    fn library_clips_prefer_document_coordinates_and_omit_non_web_sources() {
        let area = session::CaptureArea {
            x: Some(75.),
            y: None,
            left: 5.,
            top: 12.,
            width: 16.,
            height: 42.,
            viewport_width: 320.,
            viewport_height: 640.,
        };
        let source = library_source("https://example.org", "Title", "work", Some(&area))
            .expect("web source");
        let clip = source.clip.expect("clip");
        assert_eq!(
            clip.iter().map(|n| n.0).collect::<Vec<_>>(),
            [75., 12., 16., 42.]
        );
        assert_eq!(source.profile_id.as_deref(), Some("work"));
        assert_eq!(source.viewport_height.map(|n| n.0), Some(640.));
        assert!(library_source("file:///notes", "Notes", "work", None).is_none());
    }

    #[test]
    fn a_capture_s_name_is_its_page_s_title_and_when_safe_for_a_file() {
        let at = chrono::NaiveDate::from_ymd_opt(2026, 10, 25)
            .and_then(|d| d.and_hms_opt(9, 5, 7))
            .expect("a date");
        let area = CaptureKind::Area;
        assert_eq!(
            capture_name(
                "Golden Gate Bridge - Wikipedia",
                "https://en.wikipedia.org/wiki/x",
                at,
                area
            ),
            "Golden Gate Bridge - Wikipedia 2026-10-25 at 09.05.07"
        );
        assert_eq!(
            capture_name("a/b: c?", "https://x.test", at, area),
            "a b c 2026-10-25 at 09.05.07"
        );
        assert_eq!(
            capture_name(
                "",
                "https://news.ycombinator.com/item",
                at,
                CaptureKind::FullPage
            ),
            "news.ycombinator.com (Full Page) 2026-10-25 at 09.05.07"
        );
        assert_eq!(
            capture_name("", "not a url", at, area),
            "Capture 2026-10-25 at 09.05.07"
        );
        assert_eq!(
            capture_name(&"x".repeat(100), "", at, area).len(),
            60 + " 2026-10-25 at 09.05.07".len()
        );
        assert_eq!(
            capture_name("", "http://localhost:8080/a", at, CaptureKind::Portrait),
            "localhost 8080 (Portrait) 2026-10-25 at 09.05.07"
        );
    }

    #[test]
    fn a_page_is_its_address_without_its_fragment() {
        assert_eq!(page_key("https://a.test/x#y"), "https://a.test/x");
        assert_eq!(page_key("https://a.test/x"), "https://a.test/x");
    }
}
