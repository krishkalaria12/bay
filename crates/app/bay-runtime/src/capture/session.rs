//! Per-tab capture job state machine with generation guards and typed page messages.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct CapturedImage {
    pub path: String,
    pub width: f64,
    pub height: f64,
    file: Option<Arc<TemporaryFile>>,
}

#[derive(Debug)]
struct TemporaryFile(String);

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl PartialEq for CapturedImage {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && self.width == other.width && self.height == other.height
    }
}

impl CapturedImage {
    pub fn new(path: String, width: f64, height: f64) -> Self {
        Self {
            path,
            width,
            height,
            file: None,
        }
    }

    pub fn own_file(mut self) -> Self {
        if self.file.is_none() {
            self.file = Some(Arc::new(TemporaryFile(self.path.clone())));
        }
        self
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        #[derive(Deserialize)]
        struct Raw {
            path: String,
            width: f64,
            height: f64,
        }
        let r: Raw = serde_json::from_value(value.clone()).ok()?;
        (!r.path.is_empty() && r.width >= 1. && r.height >= 1.)
            .then(|| Self::new(r.path, r.width, r.height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureArea {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub viewport_width: f64,
    pub viewport_height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Selecting,
    Shooting,
    Ready,
    Markup,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub phase: Phase,
    pub url: String,
    pub image: Option<CapturedImage>,
    pub area: Option<CaptureArea>,
    pub name: String,
}

impl Session {
    fn new(phase: Phase, url: &str) -> Self {
        Self {
            phase,
            url: url.to_owned(),
            image: None,
            area: None,
            name: String::new(),
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.phase, Phase::Ready | Phase::Markup) && self.image.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shot {
    pub clip: Option<[f64; 4]>,
    pub beyond: bool,
    pub full_page: bool,
}

impl Shot {
    pub fn options(&self, pixel_ratio: f64) -> Value {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Opts {
            pixel_ratio: f64,
            #[serde(skip_serializing_if = "Option::is_none")]
            clip: Option<[f64; 4]>,
            #[serde(skip_serializing_if = "Option::is_none")]
            beyond: Option<bool>,
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            full_page: bool,
        }
        serde_json::to_value(Opts {
            pixel_ratio,
            clip: self.clip,
            beyond: self.clip.map(|_| self.beyond),
            full_page: self.full_page,
        })
        .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begin {
    Cancel,
    Busy,
    Start,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    Stale,
    Focus,
    Viewport,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Ignored,
    Cancelled,
    FullPage {
        portrait: bool,
    },
    Shoot {
        generation: u64,
        shot: Shot,
        area: CaptureArea,
    },
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    Stale,
    Failed,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageChange {
    Kept,
    Closed,
    Left,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCapture {
    x: f64,
    y: f64,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    viewport_width: f64,
    viewport_height: f64,
    #[serde(default)]
    beyond: bool,
}

#[derive(Debug, Default)]
struct TabSlot {
    generation: u64,
    session: Option<Session>,
}

#[derive(Debug, Default)]
pub struct Captures {
    tabs: HashMap<String, TabSlot>,
}

impl Captures {
    pub fn session(&self, tab_id: &str) -> Option<&Session> {
        self.tabs.get(tab_id)?.session.as_ref()
    }

    pub fn ready(&self, tab_id: &str) -> Option<&Session> {
        self.session(tab_id).filter(|s| s.is_ready())
    }

    pub fn phase(&self, tab_id: &str) -> Option<Phase> {
        self.session(tab_id).map(|s| s.phase)
    }

    pub fn tabs(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|(_, slot)| slot.session.is_some())
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn generation(&self, tab_id: &str) -> u64 {
        self.tabs.get(tab_id).map_or(0, |s| s.generation)
    }

    pub fn current(&self, tab_id: &str, generation: u64) -> bool {
        self.generation(tab_id) == generation
    }

    fn advance(&mut self, tab_id: &str) -> u64 {
        let slot = self.tabs.entry(tab_id.to_owned()).or_default();
        slot.generation += 1;
        slot.generation
    }

    pub fn cancel(&mut self, tab_id: &str) -> bool {
        let selecting = self.phase(tab_id) == Some(Phase::Selecting);
        let slot = self.tabs.entry(tab_id.to_owned()).or_default();
        slot.generation += 1;
        slot.session = None;
        selecting
    }

    pub fn begin(&self, tab_id: &str, with_drag: bool) -> Begin {
        match self.phase(tab_id) {
            Some(Phase::Selecting) if !with_drag => Begin::Cancel,
            Some(Phase::Shooting) => Begin::Busy,
            _ => Begin::Start,
        }
    }

    pub fn start_selecting(&mut self, tab_id: &str, url: &str) -> u64 {
        let generation = self.advance(tab_id);
        self.tabs.entry(tab_id.to_owned()).or_default().session =
            Some(Session::new(Phase::Selecting, url));
        generation
    }

    pub fn installed(&mut self, tab_id: &str, generation: u64, installed: bool) -> Installed {
        if !self.current(tab_id, generation) || self.phase(tab_id) != Some(Phase::Selecting) {
            return Installed::Stale;
        }
        if installed {
            return Installed::Focus;
        }
        self.shooting(tab_id);
        Installed::Viewport
    }

    fn shooting(&mut self, tab_id: &str) {
        if let Some(s) = self.tabs.get_mut(tab_id).and_then(|t| t.session.as_mut()) {
            s.phase = Phase::Shooting;
        }
    }

    pub fn message(&mut self, tab_id: &str, data: &Value) -> Message {
        if self.phase(tab_id) != Some(Phase::Selecting) {
            return Message::Ignored;
        }
        match data.get("type").and_then(Value::as_str) {
            Some("cancel") => {
                self.cancel(tab_id);
                Message::Cancelled
            }
            Some("fullPage") => {
                self.cancel(tab_id);
                Message::FullPage {
                    portrait: data.get("portrait") == Some(&Value::Bool(true)),
                }
            }
            Some("capture") => {
                let Ok(r) = serde_json::from_value::<RawCapture>(data.clone()) else {
                    if let Some(t) = self.tabs.get_mut(tab_id) {
                        t.session = None;
                    }
                    return Message::Dropped;
                };
                let all_finite = [
                    r.x,
                    r.y,
                    r.left,
                    r.top,
                    r.width,
                    r.height,
                    r.viewport_width,
                    r.viewport_height,
                ]
                .into_iter()
                .all(f64::is_finite);
                if !all_finite || r.width < 1. || r.height < 1. || r.viewport_width < 1. {
                    if let Some(t) = self.tabs.get_mut(tab_id) {
                        t.session = None;
                    }
                    return Message::Dropped;
                }
                let area = CaptureArea {
                    x: Some(r.x),
                    y: Some(r.y),
                    left: r.left,
                    top: r.top,
                    width: r.width,
                    height: r.height,
                    viewport_width: r.viewport_width,
                    viewport_height: r.viewport_height,
                };
                self.shooting(tab_id);
                Message::Shoot {
                    generation: self.generation(tab_id),
                    shot: Shot {
                        clip: Some([r.x, r.y, r.width, r.height]),
                        beyond: r.beyond,
                        full_page: false,
                    },
                    area,
                }
            }
            _ => Message::Ignored,
        }
    }

    pub fn shot(
        &mut self,
        tab_id: &str,
        generation: u64,
        image: Option<CapturedImage>,
        area: Option<CaptureArea>,
        name: String,
    ) -> Taken {
        if !self.current(tab_id, generation) || self.phase(tab_id) != Some(Phase::Shooting) {
            return Taken::Stale;
        }
        let Some(image) = image else {
            if let Some(t) = self.tabs.get_mut(tab_id) {
                t.session = None;
            }
            return Taken::Failed;
        };
        if let Some(s) = self.tabs.get_mut(tab_id).and_then(|t| t.session.as_mut()) {
            s.phase = Phase::Ready;
            s.image = Some(image);
            s.area = area;
            s.name = name;
        }
        Taken::Ready
    }

    pub fn set_markup(&mut self, tab_id: &str, on: bool) {
        if let Some(s) = self
            .tabs
            .get_mut(tab_id)
            .and_then(|t| t.session.as_mut())
            .filter(|s| s.is_ready())
        {
            s.phase = if on { Phase::Markup } else { Phase::Ready };
        }
    }

    pub fn apply_markup(&mut self, tab_id: &str, image: CapturedImage) {
        if let Some(s) = self
            .tabs
            .get_mut(tab_id)
            .and_then(|t| t.session.as_mut())
            .filter(|s| s.is_ready())
        {
            s.phase = Phase::Ready;
            s.image = Some(image);
        }
    }

    pub fn page_changed(&mut self, tab_id: &str, url: Option<&str>) -> PageChange {
        let Some(session) = self.session(tab_id) else {
            return PageChange::Kept;
        };
        match url {
            Some(url) if super::page_key(url) == super::page_key(&session.url) => PageChange::Kept,
            Some(_) => PageChange::Left,
            None => {
                self.cancel(tab_id);
                PageChange::Closed
            }
        }
    }

    pub fn closes_on_escape(&self, tab_id: &str) -> bool {
        self.phase(tab_id).is_some_and(|p| p != Phase::Selecting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TAB: &str = "page";
    const URL: &str = "https://example.com/article";

    fn area() -> Value {
        json!({"type": "capture", "x": 0, "y": 0, "left": 0, "top": 0, "width": 40, "height": 30, "viewportWidth": 800, "viewportHeight": 600})
    }
    fn img() -> CapturedImage {
        CapturedImage::new("/tmp/shot.png".into(), 100., 80.)
    }
    fn selecting(c: &mut Captures) -> u64 {
        assert_eq!(c.begin(TAB, false), Begin::Start);
        let g = c.start_selecting(TAB, URL);
        assert_eq!(c.installed(TAB, g, true), Installed::Focus);
        g
    }

    #[test]
    fn capture_flow_cancellation_stale_and_markup() {
        let mut c = Captures::default();
        assert_eq!(c.message(TAB, &area()), Message::Ignored);
        selecting(&mut c);
        assert_eq!(
            (c.begin(TAB, false), c.begin(TAB, true)),
            (Begin::Cancel, Begin::Start)
        );
        assert!(!c.closes_on_escape(TAB));
        let Message::Shoot {
            generation,
            shot,
            area: cap_area,
        } = c.message(TAB, &area())
        else {
            panic!("shoot");
        };
        assert_eq!(
            shot.options(2.),
            json!({"pixelRatio": 2.0, "clip": [0.0, 0.0, 40.0, 30.0], "beyond": false})
        );
        assert_eq!(c.begin(TAB, false), Begin::Busy);
        assert_eq!(
            c.shot(TAB, generation, Some(img()), Some(cap_area), "n".into()),
            Taken::Ready
        );
        assert!(c.ready(TAB).is_some() && c.closes_on_escape(TAB));

        c.set_markup(TAB, true);
        assert_eq!(c.phase(TAB), Some(Phase::Markup));
        let marked = CapturedImage::new("/tmp/marked.png".into(), 100., 80.);
        c.apply_markup(TAB, marked.clone());
        assert_eq!(c.ready(TAB).and_then(|s| s.image.clone()), Some(marked));

        c.cancel(TAB);
        assert!(!c.cancel(TAB));
        selecting(&mut c);
        let Message::Shoot { generation: g2, .. } = c.message(TAB, &area()) else {
            panic!()
        };
        assert_eq!(
            c.page_changed(TAB, Some("https://example.com/article#p")),
            PageChange::Kept
        );
        assert_eq!(
            c.page_changed(TAB, Some("https://example.com/next")),
            PageChange::Left
        );
        assert_eq!(c.page_changed(TAB, None), PageChange::Closed);
        assert_eq!(c.shot(TAB, g2, Some(img()), None, "n".into()), Taken::Stale);

        let g3 = c.start_selecting(TAB, URL);
        assert_eq!(c.installed(TAB, g3, false), Installed::Viewport);
        assert_eq!(c.installed(TAB, g3, true), Installed::Stale);
        assert_eq!(c.shot(TAB, g3, None, None, "n".into()), Taken::Failed);
    }

    #[test]
    fn message_validation_and_temp_file_ownership() {
        let mut c = Captures::default();
        selecting(&mut c);
        assert_eq!(c.message(TAB, &json!("capture")), Message::Ignored);
        assert_eq!(c.message(TAB, &json!({"type": "other"})), Message::Ignored);
        let mut bad = area();
        bad["width"] = json!("40");
        assert_eq!(c.message(TAB, &bad), Message::Dropped);
        selecting(&mut c);
        assert_eq!(
            c.message(TAB, &json!({"type": "fullPage", "portrait": true})),
            Message::FullPage { portrait: true }
        );
        selecting(&mut c);
        assert_eq!(
            c.message(TAB, &json!({"type": "cancel"})),
            Message::Cancelled
        );

        assert_eq!(
            CapturedImage::from_json(&json!({"path": "/tmp/a.png", "width": 10, "height": 20})),
            Some(CapturedImage::new("/tmp/a.png".into(), 10., 20.))
        );
        assert_eq!(
            CapturedImage::from_json(&json!({"path": "", "width": 10, "height": 20})),
            None
        );

        let path = std::env::temp_dir().join(format!("bay-cap-{}.png", std::process::id()));
        std::fs::write(&path, b"x").unwrap();
        let g = selecting(&mut c);
        c.shooting(TAB);
        c.shot(
            TAB,
            g,
            Some(CapturedImage::new(path.to_string_lossy().into_owned(), 10., 10.).own_file()),
            None,
            "C".into(),
        );
        let viewer = c.ready(TAB).unwrap().clone();
        c.cancel(TAB);
        assert!(path.exists());
        drop(viewer);
        assert!(!path.exists());
    }
}
