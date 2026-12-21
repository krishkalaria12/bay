//! Capture: region placement, filenames, job state, selection script, Portrait, quote cards, and Mark Up.

pub mod fragment;
pub mod markup;
pub mod portrait;
pub mod quote;
pub mod script;
pub mod session;

use chrono::{Datelike, NaiveDateTime, Timelike};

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

pub const CAPTURE_MARGIN: f64 = 16.;
pub const CAPTURE_BAR_HEIGHT: f64 = 40.;
pub const CAPTURE_BAR_GAP: f64 = 10.;
pub const COMPACT_BAR_BELOW: f64 = 740.;
pub const SIZE_HIDDEN_BELOW: f64 = 480.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub image: Frame,
    pub bar_top: f64,
    pub bar_above: bool,
}

fn clamp(v: f64, min: f64, max: f64) -> f64 {
    min.max(max.min(v))
}

pub fn place_capture(from: Frame, (pw, ph): (f64, f64)) -> Placement {
    let room = CAPTURE_BAR_HEIGHT + CAPTURE_BAR_GAP;
    let max_w = 40_f64.max(pw - CAPTURE_MARGIN * 2.);
    let max_h = 40_f64.max(ph - CAPTURE_MARGIN * 2. - room);
    let scale = 1_f64
        .min(max_w / from.width.max(1.))
        .min(max_h / from.height.max(1.));
    let (width, height) = (from.width * scale, from.height * scale);
    let x = clamp(
        from.x + (from.width - width) / 2.,
        CAPTURE_MARGIN,
        pw - CAPTURE_MARGIN - width,
    );
    let y0 = from.y + (from.height - height) / 2.;
    let bar_above = y0 + height + room > ph - CAPTURE_MARGIN && y0 - room >= CAPTURE_MARGIN;
    let y = if bar_above {
        clamp(y0, CAPTURE_MARGIN + room, ph - CAPTURE_MARGIN - height)
    } else {
        clamp(y0, CAPTURE_MARGIN, ph - CAPTURE_MARGIN - room - height)
    };
    Placement {
        image: Frame {
            x,
            y,
            width,
            height,
        },
        bar_top: if bar_above {
            y - room
        } else {
            y + height + CAPTURE_BAR_GAP
        },
        bar_above,
    }
}

pub fn source_box(
    area: Option<&session::CaptureArea>,
    image: &session::CapturedImage,
    (pw, ph): (f64, f64),
) -> Frame {
    let Some(area) = area else {
        return Frame {
            x: 0.,
            y: 0.,
            width: pw,
            height: ph,
        };
    };
    let k = pw / area.viewport_width;
    Frame {
        x: area.left * k,
        y: area.top * k,
        width: area.width * k,
        height: area.width * k * image.height / image.width.max(1.),
    }
}

pub fn bar_left(image: Frame, bar_width: f64, pane_width: f64) -> f64 {
    let center = image.x + image.width / 2.;
    8_f64.max((pane_width - bar_width - 8.).min(center - bar_width / 2.))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureKind {
    Area,
    FullPage,
    Portrait,
}

pub fn url_host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            let host = u.host_str()?;
            Some(match u.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            })
        })
        .unwrap_or_default()
}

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
    let cut: String = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect();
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

pub fn local_now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

pub fn page_key(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_source_capture_name_and_page_key() {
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
        let src = library_source("https://example.org", "Title", "work", Some(&area)).unwrap();
        assert_eq!(
            src.clip.unwrap().iter().map(|n| n.0).collect::<Vec<_>>(),
            [75., 12., 16., 42.]
        );
        assert_eq!(
            (src.profile_id.as_deref(), src.viewport_height.map(|n| n.0)),
            (Some("work"), Some(640.))
        );
        assert!(library_source("file:///notes", "Notes", "work", None).is_none());

        let at = chrono::NaiveDate::from_ymd_opt(2026, 10, 25)
            .unwrap()
            .and_hms_opt(9, 5, 7)
            .unwrap();
        assert_eq!(
            capture_name(
                "Golden Gate Bridge - Wikipedia",
                "https://en.wikipedia.org/wiki/x",
                at,
                CaptureKind::Area
            ),
            "Golden Gate Bridge - Wikipedia 2026-10-25 at 09.05.07"
        );
        assert_eq!(
            capture_name("a/b: c?", "https://x.test", at, CaptureKind::Area),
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
            capture_name("", "not a url", at, CaptureKind::Area),
            "Capture 2026-10-25 at 09.05.07"
        );
        assert_eq!(
            capture_name(&"x".repeat(100), "", at, CaptureKind::Area).len(),
            60 + " 2026-10-25 at 09.05.07".len()
        );
        assert_eq!(
            capture_name("", "http://localhost:8080/a", at, CaptureKind::Portrait),
            "localhost 8080 (Portrait) 2026-10-25 at 09.05.07"
        );
        assert_eq!(
            (page_key("https://a.test/x#y"), page_key("https://a.test/x")),
            ("https://a.test/x", "https://a.test/x")
        );
    }
}
